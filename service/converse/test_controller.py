"""Number One controls must affect only the named trial and the selected live agent."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import Mock, patch

CONTROL = Path(__file__).resolve().parent / "tools/number-one-model"


class ModelControl(unittest.TestCase):
    def setUp(self):
        self.ns = runpy.run_path(str(CONTROL))["status"].__globals__
        self.home = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.profile = self.home / "codex.toml"
        self.original = b'[converse]\nenabled = true\nmodel = "p/old" # keep\nthinking = "low"\nvoice_model = "local"\n'
        self.profile.write_bytes(self.original)
        self.agent = {"id": "instance", "session": "trial", "model": "p/old", "effort": "low", "busy": False}
        self.ns.update(PROFILE=self.profile, STARTS=self.home / "starts",
                       catalogue=lambda: {"p/old": ("low",), "p/fast": ("off", "low")},
                       request=Mock())

    def test_only_exact_headless_voice_session(self):
        session = self.home / "starts/today/session"
        session.mkdir(parents=True)
        def row(role, path):
            ids = dict(pid=42, instanceId="instance")
            info = dict(sessionFile=str(path), sessionId="trial")
            live = dict(info, model={"provider":"p", "id":"old"}, thinkingLevel="low")
            return dict(meta=dict(ids, role=role, **info), snapshot=dict(ids, ready=True,
                        session=live, busy={"settled": True}))
        target = row("rpc", session / "app.jsonl")
        live = row("rpc", self.home/"starts/today/live/session/call.jsonl")
        sessions = [row("rpc", self.home/"another/session/log.jsonl"), row("tui", session / "open.jsonl"), live, target]
        self.ns["request"].return_value = {"sessions":sessions}
        self.assertEqual(self.ns["current"](),
                         dict(self.agent, file=str(session/"app.jsonl"), owner=42, foreground=False))
        sessions.append(target)
        with self.assertRaisesRegex(RuntimeError, "More than one"):
            self.ns["current"]()

    def test_apply_without_overwriting_the_rest_of_the_profile(self):
        self.ns.update(current=Mock(side_effect=[self.agent, dict(self.agent, model="p/fast", effort="off")]))
        self.ns["request"].return_value = {"success":True}
        self.ns["apply"]("p/fast","off")
        self.assertEqual(self.profile.read_bytes(), self.original.replace(b'p/old', b'p/fast').replace(b'low', b'off'))
        self.assertEqual(self.profile.stat().st_mode & 0o777, 0o600)
        call = self.ns["request"].call_args.args
        self.assertEqual(call[:4], ("ctl","instance","rpc","switch_model"))
        self.assertEqual(json.loads(call[4]), {"selector":"p/fast","thinkingLevel":"off"})

    def test_remember_preserves_the_entire_live_call_profile_in_either_table_order(self):
        live = '[live_voice]\nvoice = "miko"\nmodel = "gpt-live-1.2-codex"\nthinking = "low" # keep\n'
        for before, after in [(live, ""), ("", live)]:
            with self.subTest(before=bool(before)):
                text = before + self.original.decode() + after
                actual = self.ns["updated"](text, "p/fast", "medium")
                expected = self.original.decode().replace('p/old', 'p/fast').replace('low', 'medium')
                self.assertEqual(actual, before + expected + after)

    def test_busy_and_stale_controls_never_switch(self):
        self.ns.update(current=lambda:dict(self.agent, busy=True))
        with self.assertRaisesRegex(RuntimeError, "finish"):
            self.ns["apply"]("p/fast","off")
        with self.assertRaisesRegex(RuntimeError, "changed"):
            self.ns["worker_command"](dict(self.agent, session="stale"),"id")
        self.ns["request"].assert_not_called()
        self.assertEqual(self.profile.read_bytes(), self.original)

    def test_denied_switch_never_changes_settings(self):
        self.ns.update(current=lambda:self.agent)
        self.ns["request"].return_value = {"success":False}
        with self.assertRaisesRegex(RuntimeError, "rejected"):
            self.ns["apply"]("p/fast","low")
        self.assertEqual(self.profile.read_bytes(), self.original)

    def test_only_the_selected_running_child_gets_the_message(self):
        self.ns.update(current=lambda:self.agent, agents=lambda _:[dict(id="a",live=True),dict(id="b",live=False)])
        self.ns["request"].return_value = {"success":True,"data":{"cancelled":True}}
        with self.assertRaisesRegex(RuntimeError,"no longer live"):
            self.ns["worker_command"](self.agent,"b")
        self.ns["worker_command"](self.agent,"a","Switch to the other file")
        fn = self.ns["request"]
        self.assertEqual(fn.call_args.args[3],"steer_subagent")
        self.assertEqual(json.loads(fn.call_args.args[-1]),dict(subagentId="a",message="Switch to the other file"))
        self.ns["worker_command"](self.agent,"a")
        self.assertEqual(fn.call_args.args[3],"cancel_subagent")

    def test_roles_show_the_running_selector_including_unresolved_entries(self):
        self.ns["request"].return_value = {"success": True, "data": {"roles": [
            dict(id="scout", configured="stale", resolved=dict(provider="test", modelId="local", thinkingLevel="auto"),
                 effort={"mode": "auto", "allowed": ["low", "medium", "high"]}),
            dict(id="tiny", configured="absent"),
        ]}}
        rows = self.ns["role_assignments"](self.agent)
        self.assertIn(("Scout", "test/local", "auto · low, medium, high"), rows)
        self.assertIn(("Tiny", "Unresolved", "—"), rows)
        self.assertEqual(len(rows), 8)

    def test_operator_mcp_configuration_follows_the_voice_project(self):
        project = self.profile.with_suffix("")
        (project / ".omp").mkdir(parents=True)
        (project / ".omp/config.yml").write_text("modelRoles: {}")
        with patch("subprocess.run") as launch:
            launch.return_value.stdout = b'{"url":"http://localhost:9012/mcp"}'
            self.assertEqual(self.ns["prepare_t3"](), project)
            self.assertTrue((project / ".omp/mcp.json").is_file())

    def test_mcp_workspace_keeps_the_url_only(self):
        root = str(self.home / "runtime")
        with patch.dict("os.environ",XDG_RUNTIME_DIR=root), patch("subprocess.run") as launch:
            launch.return_value.stdout = b'{"url":"http://127.0.0.1:12345/mcp"}'
            folder = self.ns["prepare_t3"]()
            config = (folder/".omp/mcp.json").read_text()
            self.assertEqual(json.loads(config)["mcpServers"]["t3-voice"],dict(type="http",url="http://127.0.0.1:12345/mcp"))
            launch.return_value.stdout = b'{"url":"https://example.invalid/mcp"}'
            with self.assertRaises(ValueError):
                self.ns["prepare_t3"]()
            self.assertEqual((folder/".omp/mcp.json").read_text(),config)

    def test_t3_auth_never_falls_through_to_a_model(self):
        prepare = Mock()
        rpc = Mock(return_value={"commands": [{"name": "mcp", "availability": "tui"}]})
        self.ns.update(current=lambda: self.agent, rpc=rpc, prepare_t3=prepare)
        with self.assertRaisesRegex(RuntimeError, "headless"):
            self.ns["connect_t3"]()
        prepare.assert_not_called()
        self.assertEqual(rpc.call_count, 1)
        rpc.side_effect = [{"commands": [{"name": "mcp", "availability": "headless"}]}, {"agentInvoked": False}]
        self.ns["connect_t3"]()
        rpc.assert_called_with(self.agent, "prompt", message="/mcp reauth t3-voice")
        prepare.assert_called_once_with()
