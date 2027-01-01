#!/usr/bin/env python3
"""Stands in for npu-dictate, for hey-computer-overlay in a sandbox: no microphone and no model.

    play-feed.py serve [SCENE]   listens at $XDG_RUNTIME_DIR/npu-dictate.sock
    play-feed.py play SCENE      plays a scene to everybody who listens

A scene has one event of the feed in each line, without `id`. `after` waits so many milliseconds first.
`hold` plays the SCENE of `serve`, whose event `up` and what follows wait for `stop`.
"""
import json, os, socket, sys, threading, time

PATH = os.path.join(os.environ["XDG_RUNTIME_DIR"], "npu-dictate.sock")
listeners, number, let_go, cancelled = [], [0], threading.Event(), threading.Event()


def tell(event):
    for one in list(listeners):
        try:
            one.sendall((json.dumps(event) + "\n").encode())
        except OSError:
            listeners.remove(one)


def play(scene, held):
    number[0] += 1
    let_go.clear(), cancelled.clear()
    with open(scene) as lines:
        events = [json.loads(line) for line in lines if line.strip()]
    for event in events:
        cancelled.wait(event.pop("after", 0) / 1000)
        if held and event["event"] == "up":
            let_go.wait()
        if cancelled.is_set():
            return tell({"event": "cancelled", "id": number[0]})
        tell({**event, "id": number[0]})


def serve(one, scene):
    request = one.makefile().readline().strip()
    if request == "feed":
        listeners.append(one)
        return
    if request == "hold" and not (listeners and scene):
        one.sendall(b"err nobody listens\n")
    else:
        one.sendall(b"ok\n")
        if request == "stop":
            let_go.set()
        elif request == "cancel":
            cancelled.set(), let_go.set()
        else:
            path = scene if request == "hold" else request.removeprefix("play ")
            threading.Thread(target=play, args=(path, request == "hold")).start()
    one.close()


if sys.argv[1] == "serve":
    if os.path.exists(PATH):
        os.remove(PATH)
    door = socket.socket(socket.AF_UNIX)
    door.bind(PATH)
    door.listen()
    while True:
        serve(door.accept()[0], (sys.argv + [None])[2])
else:
    one = socket.socket(socket.AF_UNIX)
    one.connect(PATH)
    one.sendall(f"play {os.path.abspath(sys.argv[2])}\n".encode())
    print(one.makefile().readline().strip())
