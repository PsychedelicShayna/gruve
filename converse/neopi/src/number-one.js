// A fresh conversation starts another session. Keep the host tools if they are
// already registered. GRUVE checks the actual tool list before the first prompt.
export default function numberOne(pi) {
    const wanted = new Set(["bash", "read", "report", "speak", "delegate"]);
    pi.on("session_start", async () => {
        await pi.setActiveTools(pi.getActiveTools().filter(name => wanted.has(name)));
    });
}
