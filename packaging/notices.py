import json
import pathlib
import subprocess
import sys


target = sys.argv[1]
metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target,
], encoding="utf-8"))

output = pathlib.Path("dist/THIRD-PARTY-NOTICES.txt")
output.parent.mkdir(exist_ok=True)
with output.open("w", encoding="utf-8") as notices:
    notices.write("Gitstore third-party notices\n\n")
    for package in sorted(metadata["packages"], key=lambda item: (item["name"], item["version"])):
        if package["source"] is None:
            continue
        root = pathlib.Path(package["manifest_path"]).parent
        files = {
            path for path in root.iterdir()
            if path.is_file() and path.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE"))
        }
        if package["license_file"]:
            files.add(root / package["license_file"])
        notices.write(f"{package['name']} {package['version']}\n")
        notices.write(f"License: {package['license'] or 'See the license text'}\n")
        notices.write(f"Source: {package['repository'] or 'https://crates.io/crates/' + package['name']}\n\n")
        for path in sorted(files):
            notices.write(f"{path.name}\n{path.read_text(encoding='utf-8', errors='replace')}\n\n")
