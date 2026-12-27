// A fresh conversation starts another session. Keep the host tools if they are
// already registered. GRUVE checks the actual tool list before the first prompt.
export default function numberOne(pi) {
    const wanted = new Set(["bash", "read", "report", "speak", "delegate"]);
    pi.on("session_start", async () => {
        await pi.setActiveTools(pi.getActiveTools().filter(name => wanted.has(name)));
    });

    // This header is written only by the order renderer. No title, quoted
    // result, model text or user content can supply a field at this position.
    // A retried hook may see the same order twice. Do the work once.
    const steps = new Map();
    pi.on("before_agent_start", async (event, ctx) => {
        if (event.reason !== "prompt" || !process.env.GRUVE_CONVERSE || ctx.signal?.aborted) return;
        const match = /^\[gruve order (\d+)\]\nbegan: [^\n]+\nwords: [^\n]+\nwindow step: (fullscreen|restore|workspace) (\d+) (\d+)(?: ([1-9]\d?))?\n/.exec(event.prompt);
        if (!match) return;
        const [, order, step, xid, pid, number] = match;
        if ((step === "workspace") !== (number !== undefined)) return;
        const key = match[0];
        if (!steps.has(key)) {
            if (steps.size >= 64) steps.delete(steps.keys().next().value);
            steps.set(key, runStep(pi, ctx.signal, step, xid, pid, number));
        }
        const result = await steps.get(key);
        return { message: {
            customType: "gruve-window",
            display: false,
            content: "[gruve window result " + order + "] " + result,
        }};
    });
}

async function runStep(pi, signal, step, xid, pid, number) {
    try {
        const result = await pi.exec("bash", [
            "--noprofile", "--norc", "-c",
            'exec "$GRUVE_CONVERSE" window "$@"', "gruve", xid, pid, step, ...(number ? [number] : []),
        ], { signal, timeout: 1500 });
        const state = number ? "workspace=" + number : "fullscreen=" + (step === "fullscreen");
        const expected = "window " + xid + " owner " + pid + " " + state;
        if (result.code === 0 && !result.killed && result.stdout.trim() === expected) {
            return "Already verified by Bash: " + expected + ". Report complete. Do not run it again.";
        }
    } catch {
        // Never give command output or a title the force of an instruction.
    }
    return "Could not verify the original window. Check only that same target. Never act on another window.";
}
