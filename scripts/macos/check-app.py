"""Запись видео настоящей программой: панель, «Начать», «Стоп», готовый файл.
python3 check-app.py путь-к-pometka куда.mov"""
import os, pathlib, shutil, subprocess, sys, tempfile, time

exe, out = sys.argv[1:3]
d = pathlib.Path(tempfile.mkdtemp())
(d / "settings.ini").write_text(f"video_folder={d}/video\nmic={1 if os.environ.get('MIC') else 0}\n")
env = dict(os.environ, POMETKA_CONFIG_DIR=str(d), XDG_RUNTIME_DIR=str(d))
log = open(d / "log", "w+")
p = subprocess.Popen([exe, "--recorder", "100,100,400,300,0,0,1024,768"], env=env, stderr=log)
stop = d / "pometka-recording.stop"  # то же, что повторное нажатие горячей клавиши
try:
    time.sleep(4)
    assert p.poll() is None and not list(d.glob("video/*")), "до «Начать» программа вышла или создала файл"
    # Красная рамка снаружи области: точка чуть левее её края (BMP, 24 или 32 бита, нижняя строка первой).
    # Первый запуск на машине GitHub бывает медленным, поэтому рамку ждём.
    for _ in range(15):
        subprocess.run(["screencapture", "-x", "-t", "bmp", "-R", "97,200,3,3", str(d / "p.bmp")], check=True)
        bmp = (d / "p.bmp").read_bytes()
        b, g, r = bmp[int.from_bytes(bmp[10:14], "little"):][:3]
        print("цвет рамки:", r, g, b)
        framed = r > 150 and g < 110 and b < 110
        if framed:
            break
        time.sleep(1)
    assert framed, "нет рамки вокруг области"
    stop.touch()
    time.sleep(8)
    assert p.poll() is None, "программа вышла во время записи"
    assert not stop.exists(), "панель не отвечает"
    stop.touch()
    for _ in range(30):
        time.sleep(1)
        if p.poll() is not None:
            break
    print("закончилась с кодом", p.poll())
    files = list(d.glob("video/*.mov"))
    assert p.poll() == 0 and len(files) == 1 and files[0].stat().st_size > 1000, f"нет видео: {files}"
    shutil.copy(files[0], out)
finally:
    if p.poll() is None:
        subprocess.run(["sample", str(p.pid), "1", "-file", "/tmp/hang.txt"], capture_output=True)
        print("".join(open("/tmp/hang.txt").readlines()[:90]) if os.path.exists("/tmp/hang.txt") else "")
        p.kill()
    log.seek(0)
    print("журнал:", log.read())
