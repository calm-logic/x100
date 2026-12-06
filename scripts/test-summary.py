"""Report nextest outcomes after accounting for prerequisites recorded by the tests."""

import re
import sys
import xml.etree.ElementTree as ET

passed = failed = 0
skipped = []
for test in ET.parse(sys.argv[1]).iter("testcase"):
    if test.find("failure") is not None or test.find("error") is not None:
        failed += 1
        continue
    if test.find("skipped") is not None:
        continue
    output = "\n".join(test.findtext(tag) or "" for tag in ("system-out", "system-err"))
    markers = re.findall(r"^SKIPPED [^\n]*?: needs ([^\n]+)", output, re.MULTILINE)
    if markers:
        skipped.append((test.get("classname"), test.get("name"), ", ".join(sorted(set(markers)))))
    else:
        passed += 1

for binary, name, need in sorted(skipped):
    print(f"SKIPPED {binary} {name}: needs {need}")
print(f"Checked {passed} passed, {failed} failed, {len(skipped)} skipped for prerequisites")
