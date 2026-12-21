import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("audit", Path(__file__).with_name("audit-services.py"))
audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit)


class InventoryTests(unittest.TestCase):
    def test_sync_regressions_and_compatibility(self):
        with tempfile.TemporaryDirectory() as root, patch.object(audit, "ROOT", Path(root)):
            source = Path("app/src/view.rs")
            dest = Path(root) / source
            dest.parent.mkdir(parents=True)
            dest.write_text('''use warp_core::App;
let id = "https://docs.warp.dev/errors/invalid_request";
let url = "wss://api.warp.dev/graphql";
let host = "new.warp.dev";
button("Upgrade now");
open_url("https://docs.warp.dev/terminal/");
let session = "WARP_SESSION_ID";
// License https://mozilla.org/MPL/2.0/
''')
            result = audit.inventory([source])
            for category, literal in [
                ("runtime-review", "wss://api.warp.dev/graphql"),
                ("runtime-review", "new.warp.dev"),
                ("commercial", '"Upgrade now"'),
                ("protocol", "WARP_SESSION_ID"),
                ("protocol", "https://docs.warp.dev/errors/invalid_request"),
                ("link", "https://docs.warp.dev/terminal/"),
                ("attribution", "https://mozilla.org/MPL/2.0/"),
            ]:
                self.assertIn(f"{category}\tapp\t{source}\t{literal}\t1\n", result)
            self.assertNotIn("warp_core", result)
            dest.write_text(dest.read_text() * 2)
            self.assertIn('"Upgrade now"\t2\n', audit.inventory([source]))
            fixture = source.with_name("view_tests.rs")
            dest.rename(Path(root) / fixture)
            self.assertIn("fixture\tapp", audit.inventory([fixture]))


if __name__ == "__main__":
    unittest.main()
