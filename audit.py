"""Isolated Windows functional tests. Never use a personal WebView2 folder here."""
from collections import Counter
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent


def run_test(name, **options):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("WEBVIEW2_")}
    env.update(options)
    subprocess.run(["cargo", "test", "--offline", "--locked", "--", "--ignored", "--exact",
                    "browser::audit::" + name, "--nocapture"], cwd=ROOT, env=env, check=True)


def tls_test(tmp):
    # One-use test certificate. No trust store changes or connections outside loopback.
    openssl = shutil.which("openssl") or r"C:\Program Files\Git\usr\bin\openssl.exe"
    cert, key = tmp / "local.pem", tmp / "key.pem"
    subprocess.run([openssl, "req", "-newkey", "rsa:2048", "-nodes", "-x509",
                    "-days", "1", "-subj", "/CN=localhost", "-addext",
                    "subjectAltName=IP:127.0.0.1", "-keyout", str(key), "-out", str(cert)],
                   check=True, stderr=subprocess.PIPE)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen()
        sock.settimeout(0.25)
        stopped = threading.Event()

        def serve():
            while not stopped.is_set():
                try:
                    conn, _ = sock.accept()
                    with conn:
                        conn.settimeout(1)
                        with ctx.wrap_socket(conn, server_side=True) as tls:
                            tls.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                except OSError:
                    continue

        thread = threading.Thread(target=serve, daemon=True)
        thread.start()
        try:
            run_test("runtime_events", WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--use-fake-device-for-media-stream",
                     GC_LOCAL_TLS_PORT=str(sock.getsockname()[1]))
        finally:
            stopped.set()
            thread.join(2)


def release_start(folder, log):
    import ctypes
    import hashlib
    from ctypes import wintypes
    binary = ROOT / "GameCinema.exe"
    versions = {
        "46c900c357ffe5d1523385eac5e61e3f7daa06c5a63369010f6c357d369ea388": "0.4.1",
        "08b5798d6c6548f118c224ac7404263d1d032ab7614575adeb46b74ef1ab6935": "0.4.2",
        "358dff51b5ac033b743af402cfefd02fcffbd24be0b5c9203035b2b1988272e5": "0.4.3",
    }
    version = versions.get(hashlib.sha256(binary.read_bytes()).hexdigest())
    if not version:
        raise RuntimeError("Not a checked GameCinema release")
    ui = ctypes.WinDLL("user32")
    ui.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]
    ui.FindWindowW.restype = wintypes.HWND
    ui.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
    ui.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
    if ui.FindWindowW("GameCinema.Panel", None):
        raise RuntimeError("Close GameCinema before starting the isolated release")
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("WEBVIEW2_")}
    env.update(LOCALAPPDATA=str(folder), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--log-net-log="{log}"')
    child = subprocess.Popen([binary], cwd=ROOT, env=env)
    try:
        time.sleep(11)
        if child.poll() is not None or not (folder / "GameCinema/WebView2").is_dir():
            raise RuntimeError("No isolated profile")
    finally:
        pid = wintypes.DWORD()
        for cls in ("GameCinema.Browser", "GameCinema.Panel"):
            window = ui.FindWindowW(cls, None)
            if window and ui.GetWindowThreadProcessId(window, ctypes.byref(pid)) and pid.value == child.pid:
                ui.PostMessageW(window, 0x10, 0, 0)
                break
        child.wait(timeout=12)
    print(f"Release {version}, clean folder verified, exit:", child.returncode)


def baseline(tmp, release=False):
    log = tmp / "baseline.json"
    if release:
        release_start(tmp, log)
    else:
        run_test("clean_start", WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=f'--log-net-log="{log}"')
    for _ in range(50):
        try:
            data = json.loads(log.read_bytes())
            break
        except (FileNotFoundError, json.JSONDecodeError):
            time.sleep(.2)
    else:
        raise RuntimeError("No complete NetLog")
    names = {i: k for k, i in data["constants"]["logEventTypes"].items()}
    counts = Counter()
    hosts = Counter()
    for event in data["events"]:
        kind = names[event["type"]]
        params = event.get("params", {})
        if event.get("phase") == 1:
            counts[kind] += 1
            if kind == "URL_REQUEST_START_JOB":
                url = urlsplit(params.get("url", ""))
                hosts[url.hostname or ("scheme:" + url.scheme)] += 1
    print("NetLog events:", len(data["events"]))
    print("Starts:", {k: counts[k] for k in ("TCP_CONNECT", "SSL_CONNECT", "UDP_CONNECT",
                                             "QUIC_SESSION", "URL_REQUEST_START_JOB")})
    print("Request host counts (no paths, headers or query strings):", dict(hosts))
    time.sleep(1)


if __name__ == "__main__":
    (ROOT / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as temp:
        if sys.argv[1:] == ["network"]:
            baseline(Path(temp))
        elif sys.argv[1:] == ["release"]:
            baseline(Path(temp), release=True)
        elif sys.argv[1:] == ["events"]:
            tls_test(Path(temp))
        else:
            sys.exit("Use: python audit.py events | network | release")
