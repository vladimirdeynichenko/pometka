"""Как ведёт себя screencapture при записи видео: разные ключи и способы остановки."""
import os, signal, subprocess, sys, time

R = "-R100,100,400,300"
CASES = [
    ("как в 0.6.1: -V60, Ctrl+C", ["-V60", R], "int"),
    ("-V60, клавиша", ["-V60", R], "key"),
    ("без -V, Ctrl+C", [R], "int"),
    ("без -V, клавиша", [R], "key"),
    ("-V4 до конца", ["-V4", R], None),
    ("без -V, без -R, клавиша", [], "key"),
    ("микрофон, -V60, Ctrl+C", ["-g", "-V60", R], "int"),
    ("микрофон, без -V, клавиша", ["-g", R], "key"),
]
for name, keys, how in CASES:
    out = "/tmp/probe.mov"
    if os.path.exists(out):
        os.remove(out)
    p = subprocess.Popen(["/usr/sbin/screencapture", "-v", "-C", "-x", *keys, out], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    t = time.time()
    time.sleep(5)
    early = p.poll()
    if early is None and how == "int":
        p.send_signal(signal.SIGINT)
    if early is None and how == "key":
        p.stdin.write(b"\n")
        p.stdin.flush()
    try:
        code = p.wait(12)
    except subprocess.TimeoutExpired:
        p.kill()
        code = "не остановился"
        p.wait()
    took = time.time() - t
    time.sleep(2)
    size = os.path.getsize(out) if os.path.exists(out) else None
    err = p.stderr.read().decode(errors="replace").strip()
    print(f"{'ФАЙЛ ' if size else 'ПУСТО'} | {name} | вышел раньше: {early} | код {code} | {took:.1f} с | байт {size} | {err!r}", flush=True)
