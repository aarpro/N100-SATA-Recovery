"""Check the project version, or update all versioned files together."""
from pathlib import Path
import re
import sys
import tomllib

old = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
new = sys.argv[1] if len(sys.argv) == 2 else old
for v in (old, new):
    if not re.fullmatch(r"0\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-beta\.[1-9]\d*)?", v):
        sys.exit(f"Invalid version {v}")
if len(sys.argv) > 2:
    sys.exit("version.py [version]")
changes = {}
for name, count in {
    "Cargo.toml": 1, "Cargo.lock": 1, "live/init": 2, "live/ci.sh": 1,
    "live/check_font.py": 1, "live/check-vm.py": 2, "live/panel.html": 2,
    "live/screen.go": 1,
}.items():
    path = Path(name)
    data = path.read_text()
    pattern = rf"(?<![.\w-]){re.escape(old)}(?![\w-]|\.\d)" if name != "live/ci.sh" else rf"(?<=Recovery-){re.escape(old)}(?=\.img)"
    changes[path], found = re.subn(pattern, new, data)
    if found != count:
        sys.exit(f"Version mismatch in {name}")
if new != old:
    for path, data in changes.items():
        path.write_text(data)
print(new)
