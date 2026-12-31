import json, os, subprocess, sys
repo = sys.argv[1]
env = dict(os.environ, PYTHONPATH=os.path.join(repo, "src"), PYTHONIOENCODING="utf-8")
cases = {
    "HELP_MAIN": ["--help"],
    "HELP_LIST": ["list", "--help"],
    "HELP_CHECK": ["check", "--help"],
    "HELP_MATTER": ["matter", "--help"],
    "HELP_MATTER_INIT": ["matter", "init", "--help"],
    "HELP_MATTER_DECIDE": ["matter", "decide", "--help"],
    "HELP_DECISION": ["decision", "--help"],
    "HELP_DECISION_ASSEMBLE": ["decision", "assemble", "--help"],
    "HELP_DECISION_VERIFY": ["decision", "verify", "--help"],
}
out = ["//! Exact argparse help texts (captured from legacy CLI; embedded for --help / no-arg / -h).\n"]
for name, args in cases.items():
    r = subprocess.run([sys.executable, "-m", "clauseproof.cli", *args], capture_output=True, env=env, cwd=repo)
    text = r.stdout.decode("utf-8").replace("\r\n", "\n")
    out.append("pub const %s: &str = %s;\n" % (name, json.dumps(text, ensure_ascii=False)))
open(os.path.join(repo, "crates", "clauseproof-cli", "src", "help_text.rs"), "w", encoding="utf-8", newline="\n").write("".join(out))
print("ok", len(out))
