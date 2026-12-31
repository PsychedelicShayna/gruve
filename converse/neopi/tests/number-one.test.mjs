// Run with node --test tests/number-one.test.mjs. No shell or model is started.
import { strict as assert } from "node:assert";
import { test } from "node:test";
import { chmod, mkdtemp, mkdir, realpath, readFile, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import numberOne, {threadStatus, VOICE_SYSTEM} from "../src/number-one.js";

const prompt = "[gruve order 3]\nbegan: wake\nwords: your choice\nwindow step: fullscreen 31 42\nwindow then: \"first\"";
const step = { reason: "prompt", prompt };
process.env.GRUVE_CONVERSE = "/example/with a space/gruve-converse";
delete process.env.GRUVE_OPERATOR;
delete process.env.GRUVE_TASK_GUIDE;
delete process.env.GRUVE_VOICE_SESSIONS;

test("a bounded nested delegation gets the shared guide once, ordinary calls stay unchanged", async t => {
    const root = await mkdtemp(join(tmpdir(), "voice-project-"));
    t.after(() => rm(root, { recursive: true, force: true }));
    const guide = join(root, "task-tool.md");
    const folder = join(root, "session");
    await mkdir(folder);
    await writeFile(guide, "## Task tool usage\n| selector | [level] | cost |");
    const handlers = {};
    const rules = { min() {return this;}, max() {return this;}, int() {return this;},
        optional() {return this;}, positive() {return this;}, describe() {return this;} };
    try {
        process.env.GRUVE_OPERATOR = "1";
        process.env.GRUVE_TASK_GUIDE = guide;
        process.env.GRUVE_VOICE_SESSIONS = folder;
        numberOne({
            zod: new Proxy({}, { get: () => () => rules }),
            on(name, handler) { handlers[name] = handler; },
            registerTool() {},
        });
    } finally {
        delete process.env.GRUVE_OPERATOR;
        delete process.env.GRUVE_TASK_GUIDE;
        delete process.env.GRUVE_VOICE_SESSIONS;
    }
    const tasks = [{agent: "sample/local:low", task: "One authorized child."}];
    const marker = "[GRUVE_TASK_GUIDE]";
    const insert = context => handlers.tool_call({toolName:"task", input:{context, tasks}});
    assert.equal(await insert("ordinary context"), undefined);
    assert.equal(await insert("quoted " + marker), undefined);
    const expanded = await insert(["One level only.", marker, marker].join("\n"));
    assert.deepEqual(expanded.input.tasks, tasks);
    assert.equal(expanded.input.context.trim(), "One level only.\n" + await readFile(guide, "utf8"));
    assert.equal(await handlers.tool_call({toolName:"read", input:{context:marker}}), undefined);
    for (const [event, name] of [["session_start","first"],["session_switch","second"]]) {
        const sessionManager = {getSessionFile: () => join(folder, name+".jsonl")};
        await handlers[event]({}, {sessionManager});
        await handlers[event]({}, {sessionManager});
        assert.equal(await realpath(join(folder, name, "chronicler")), join(root, "chronicler", name));
    }
    const prior = join(folder, "prior", "chronicler");
    await mkdir(prior, { recursive: true });
    await writeFile(join(prior, "keep"), "intact");
    await handlers.session_start({}, {sessionManager:{getSessionFile: () => join(folder, "prior.jsonl")}});
    assert.equal(await readFile(join(prior, "keep"), "utf8"), "intact");
});

test("operator keeps native tools and adds GRUVE, T3 and window controls", async () => {
    const rules = { min() {return this;}, max() {return this;}, int() {return this;},
        optional() {return this;}, positive() {return this;}, describe() {return this;} };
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
    assert.deepEqual(Object.keys(tools).sort(),
        ["gruve","gruve_conversations","gruve_profile","t3_code","voice_threads", "voice_window"]);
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

test("both GRUVE tools send plain JSON to the control command, and each new order gets the context", async t => {
    const home = await mkdtemp(join(tmpdir(), "voice-home-"));
    t.after(() => rm(home, { recursive: true, force: true }));
    await mkdir(join(home, ".local/bin"), { recursive: true });
    const exe = join(home, ".local/bin/gruve");
    await writeFile(exe, '#!/bin/sh\ncase "$(cat | tee "$HOME/input")" in *fail*) echo "gruve: refused" >&2; exit 1;; esac\necho "{\\"args\\":\\"$*\\"}"\n');
    await chmod(exe, 0o755);
    const tools = {}, handlers = [], enums = [];
    const rules = new Proxy({}, { get: (_, key) => key === "then" ? undefined : () => rules });
    const before = process.env.HOME;
    process.env.GRUVE_OPERATOR = "1";
    process.env.HOME = home;
    try {
        numberOne({
            zod: new Proxy({}, { get: (_, key) => (...args) => { if (key === "enum") enums.push(args[0]); return rules; } }),
            on(name, handler) { if (name === "before_agent_start") handlers.push(handler); },
            registerTool(tool) { tools[tool.name] = tool; },
            getActiveTools: () => ["gruve", "bash"],
        });
        const sent = async () => JSON.parse(await readFile(join(home, "input"), "utf8"));
        const changes = { provider: "soniox", mode: "Streaming; rm -rf $HOME", max_seconds: null };
        const reply = await tools.gruve.execute("one", { action: "set", changes });
        assert.equal(JSON.parse(reply.content[0].text).args, "control");
        assert.deepEqual(await sent(), { action: "set", changes });
        await tools.gruve_profile.execute("two", { action: "duplicate", new_name: "Race $(id)" });
        assert.deepEqual(await sent(), { action: "profile_duplicate", new_name: "Race $(id)" });
        await tools.gruve_profile.execute("live", { action: "live_editing", mode: "apply", allow_luna: true });
        assert.deepEqual(await sent(), { action: "profile_live_editing", mode: "apply", allow_luna: true });
        const request = "Use Haiku; $(id)\nand 'nothing' else.";
        await tools.gruve_profile.execute("draft", { action: "draft", based_on: "current", new_name: "Fast", request });
        assert.deepEqual(await sent(), { action: "profile_draft", based_on: "current", new_name: "Fast", request });
        await tools.gruve_profile.execute("save", { action: "save", draft: "0badcafe" });
        assert.deepEqual(await sent(), { action: "profile_save", draft: "0badcafe" });
        await assert.rejects(tools.gruve_profile.execute("three", { action: "use", name: "fail" }), /refused/);
        await tools.gruve_conversations.execute("open", { action: "open", which: "tax form; $(id)" });
        assert.deepEqual(await sent(), { action: "conversation_open", which: "tax form; $(id)" });
        await tools.gruve_conversations.execute("list", { action: "list" });
        assert.deepEqual(await sent(), { action: "conversation_list" });
    } finally {
        process.env.HOME = before;
        delete process.env.GRUVE_OPERATOR;
    }
    // The settings catalogue names the settings. A second list here would go out of date.
    assert.ok(!enums.flat().some(name => ["show_words", "engine", "provider"].includes(name)));
    const { systemPrompt } = handlers[0]({ reason: "prompt", systemPrompt: ["Own instructions."] });
    assert.deepEqual(systemPrompt.slice(0, 2), ["Own instructions.", VOICE_SYSTEM]);
    assert.match(systemPrompt[2], /bash, gruve/);
    for (const name of VOICE_SYSTEM.match(/\bgruve_\w+/g)) assert.ok(tools[name], name);
});

test("a waiting task is not automatically a request for the human",()=>{
    const work=threadStatus({status:"waiting",pendingRequestCount:0,pendingBackgroundTasks:[{description:"App build"}]});
    assert.equal(work.needs_input,false);
    assert.equal(work.tasks[0].description,"App build");
    assert.match(work.reason,/Background/);
    assert.equal(threadStatus({waitingForInput:true}).needs_input,true);
    assert.equal(threadStatus({pendingRequestCount:2}).needs_input,true);
    assert.match(threadStatus({blockedOnThreadWait:true}).reason,/another thread/);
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
