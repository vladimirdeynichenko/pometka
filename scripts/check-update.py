"""Обновление настоящей программой: вместо GitHub — ответ и файл выпуска из этой сборки.
python3 scripts/check-update.py dist/файл-выпуска [программа]
Windows: ставит Setup.exe и обновляет установленную копию; Mac: файл .dmg и Pometka.app; Linux: архив и программа."""
import hashlib, json, os, pathlib, shutil, subprocess, sys, tempfile, time

sys.stdout.reconfigure(encoding="utf-8")  # консоль Windows на GitHub не знает кириллицы
asset = pathlib.Path(sys.argv[1]).resolve()
d = pathlib.Path(tempfile.mkdtemp())
shutil.copy(asset, d / asset.name)
base = d.as_uri()
data = asset.read_bytes()


def answer(name, digest):
    (d / name).write_text(json.dumps({"tag_name": "v99.0.0", "body": "Проверка", "assets": [
        {"browser_download_url": f"{base}/{asset.name}", "size": len(data), "digest": "sha256:" + digest}]}), encoding="utf-8")


answer("good.json", hashlib.sha256(data).hexdigest())
answer("bad.json", "0" * 64)


def update(exe, name):
    env = dict(os.environ, POMETKA_UPDATE_API=f"{base}/{name}", POMETKA_CONFIG_DIR=str(d))
    return subprocess.run([str(exe), "--update"], env=env, timeout=120).returncode


def wait(what, ready):
    for _ in range(60):
        if ready():
            return
        time.sleep(1)
    raise SystemExit("не дождались: " + what)


if sys.platform == "win32":
    subprocess.run([str(asset), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"], check=True, timeout=120)
    home = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "Pometka"
    exe, sign = home / "pometka.exe", home / "README.md"
    tray = lambda: b"pometka.exe" in subprocess.run(["tasklist"], capture_output=True).stdout
    wait("значок в трее после установки", tray)
    sign.unlink()  # вернёт только новая установка
    assert update(exe, "bad.json") != 0 and not sign.exists(), "поставлен файл с чужой контрольной суммой"
    update(exe, "good.json")
    wait("установка поверх", sign.exists)
    time.sleep(3)
    wait("значок в трее после обновления", tray)
elif sys.platform == "darwin":
    app = d / "Applications" / "Pometka.app"
    shutil.copytree(sys.argv[2], app, symlinks=True)
    exe, sign = app / "Contents/MacOS/pometka", app / "Contents/Resources/old"
    sign.touch()
    assert update(exe, "bad.json") != 0 and sign.exists(), "поставлен файл с чужой контрольной суммой"
    assert update(exe, "good.json") == 0 and not sign.exists(), "программа не заменилась"
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
    assert [p.name for p in app.parent.iterdir()] == ["Pometka.app"], "остались лишние файлы"
else:
    exe = d / "bin" / "pometka"
    exe.parent.mkdir()
    shutil.copy(sys.argv[2], exe)
    with open(exe, "ab") as f:
        f.write(b"OLD")
    assert update(exe, "bad.json") != 0 and exe.read_bytes().endswith(b"OLD"), "поставлен файл с чужой контрольной суммой"
    assert update(exe, "good.json") == 0 and not exe.read_bytes().endswith(b"OLD"), "программа не заменилась"
    assert [p.name for p in exe.parent.iterdir()] == ["pometka"], "остались лишние файлы"
print("Обновление:", subprocess.run([str(exe), "--version"], capture_output=True, text=True).stdout.strip() or "установлено")
