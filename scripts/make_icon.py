"""src/icon.svg -> src-tauri/icons/icon.png and icon.ico, drawn by Edge. Needs Pillow.
python scripts/make_icon.py"""
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"

with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    page, shot = Path(tmp, "i.html"), Path(tmp, "i.png")
    svg = (ROOT / "src" / "icon.svg").read_text("utf-8").replace("<svg ", '<svg width="1024" height="1024" ', 1)
    page.write_text(f'<body style="margin:0;background:transparent">{svg}', "utf-8")
    subprocess.run([EDGE, "--headless=new", f"--user-data-dir={tmp}/edge", "--window-size=1024,1100", "--default-background-color=00000000",
                    f"--screenshot={shot}", page.as_uri()], check=True, capture_output=True, timeout=60)
    big = Image.open(shot).convert("RGBA").crop((0, 0, 1024, 1024))
    big.load()
out = ROOT / "src-tauri" / "icons"
big.resize((512, 512), Image.LANCZOS).save(out / "icon.png")
big.resize((256, 256), Image.LANCZOS).save(out / "icon.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
