// Run with node --test tests/number-one.test.mjs. No shell or model is started.
import { strict as assert } from "node:assert";
import { test } from "node:test";
import numberOne from "../src/number-one.js";

const prompt = "[gruve order 3]\nbegan: wake\nwords: your choice\nwindow step: fullscreen 31 42\nwindow then: \"first\"";
const step = { reason: "prompt", prompt };
process.env.GRUVE_CONVERSE = "/example/with a space/gruve-converse";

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
