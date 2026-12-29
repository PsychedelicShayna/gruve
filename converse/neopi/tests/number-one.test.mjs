// Run with node --test tests/number-one.test.mjs. No shell or model is started.
import { strict as assert } from "node:assert";
import { test } from "node:test";
import numberOne from "../src/number-one.js";

const prompt = "[gruve order 3]\nbegan: wake\nwords: your choice\nwindow step: fullscreen 31 42\nwindow then: \"first\"";
const step = { reason: "prompt", prompt };
process.env.GRUVE_CONVERSE = "/example/with a space/gruve-converse";
delete process.env.GRUVE_OPERATOR;

test("only operator mode adds the two desktop tools and keeps the full tool set", async () => {
    const rules = { min() {return this;}, max() {return this;}, int() {return this;},
        optional() {return this;}, positive() {return this;} };
    const tools = {}, calls = [];
    process.env.GRUVE_OPERATOR = "1";
    try {
        numberOne({
            zod: new Proxy({}, { get: () => () => rules }),
            on(name) { assert.notEqual(name, "session_start"); },
            registerTool(tool) { tools[tool.name] = tool; },
            async exec(...args) { calls.push(args); return {code: 0, stdout: "project data"}; },
        });
    } finally {
        delete process.env.GRUVE_OPERATOR;
    }
    assert.deepEqual(Object.keys(tools).sort(), ["voice_threads", "voice_window"]);
    const {signal} = new AbortController();
    const read = params => tools.voice_threads.execute("example", params, signal);
    assert.equal((await read({project: "one path"})).content[0].text, "project data");
    await read({thread: "one", messages: 3});
    assert.equal(calls[0][0], "t3");
    assert.deepEqual(calls[0][1], ["thread", "list", "--project", "one path", "--json"]);
    assert.equal(calls[0][2].signal, signal);
    assert.deepEqual(calls[1][1], ["thread", "show", "one", "--messages", "3", "--json"]);
    for (const selection of [{}, {thread: "--help"}, {thread: "one", project: "two"}]) {
        await assert.rejects(read(selection), /either/);
    }
    assert.equal(calls.length, 2);
    const window = params => tools.voice_window.execute("example", params, signal);
    await assert.rejects(window({action: "type"}), /text/);
    await assert.rejects(window({action: "workspace"}), /destination/);
});

function harness(reply) {
    const calls = [];
    const handlers = {};
    numberOne({
        on(name, handler) { handlers[name] = handler; },
        async exec(...args) { calls.push(args); return reply; }
    });
    return { calls, prepare: (event, ctx = {}) => handlers.before_agent_start(event, ctx) };
}

test("one verified change even if NeoPi prepares a turn twice", async () => {
    const { prepare, calls } = harness({ code: 0, stdout: "window 31 owner 42 fullscreen=true\n" });
    const [first, second] = await Promise.all([prepare(step), prepare(step)]);
    assert.deepEqual(first, second);
    assert.match(first.message.content, /Already verified/);
    assert.equal(calls.length, 1);
    const [[program, args, options]] = calls;
    assert.equal(program, "bash");
    assert.deepEqual(args.slice(-3), ["31", "42", "fullscreen"]);
    assert.equal(options.timeout, 1500);
});

test("old, quoted and cancelled steps cannot run", async () => {
    const { prepare, calls } = harness();
    await prepare({ ...step, reason: "revive" });
    await prepare(step, { signal: AbortSignal.abort() });
    for (const text of ["[gruve news]\n" + prompt, "[gruve order 4]\nbegan: typed\nwords: your choice\n\n" + prompt,
        prompt.replace("31 42", "31 42; command"), prompt.replace("fullscreen", "delete")]) {
        await prepare({ ...step, prompt: text });
    }
    assert.equal(calls.length, 0);
});

test("a workspace number is a separate argument with an exact destination check", async () => {
    const event = field => ({ ...step, prompt: prompt.replace("fullscreen 31 42", field) });
    const { prepare, calls } = harness({ code: 0, stdout: "window 31 owner 42 workspace=3\n" });
    for (const field of ["workspace 31 42", "workspace 31 42 0", "workspace 31 42 3; focus",
        "workspace 31 42 999", "restore 31 42 3"]) {
        await prepare(event(field));
    }
    assert.equal(calls.length, 0);
    assert.match((await prepare(event("workspace 31 42 3"))).message.content, /Already verified/);
    assert.deepEqual(calls[0][1].slice(-4), ["31", "42", "workspace", "3"]);
    assert.match((await prepare(event("workspace 31 42 4"))).message.content, /Could not verify/);
});

test("untrusted output cannot assert a result or become a model instruction", async () => {
    for (const reply of [{code: 1, stdout: "window 31 owner 42 fullscreen=true"},
        {code: 0, stdout: "untrusted"}, {code: 0, stdout: "window 31 owner 43 fullscreen=true"}]) {
        const { prepare } = harness(reply);
        const { message } = await prepare(step);
        assert.match(message.content, /Could not verify/);
        assert.doesNotMatch(message.content, /untrusted|Already verified/);
    }
});
