"""Benchmark: start llama-server with a model/config, run every sample x mode, record timings and outputs.

usage: python bench.py <model.gguf> <label> [extra llama-server args...]
"""
import json, subprocess, sys, time, urllib.request, pathlib, statistics

ROOT = pathlib.Path(__file__).resolve().parent.parent
SERVER = ROOT / "runtime" / "llama" / "llama-server.exe"
PORT = 8799
prompts = json.loads((ROOT / "prompts.json").read_text(encoding="utf-8"))
samples = [s.strip() for s in (ROOT / "bench" / "samples.txt").read_text(encoding="utf-8").split("---") if s.strip()]
modes = [m for m in prompts["modes"] if len(sys.argv) < 5 or True]
only_modes = None

model, label, extra = sys.argv[1], sys.argv[2], sys.argv[3:]
args = [str(SERVER), "-m", str(ROOT / "runtime" / "models" / model), "--port", str(PORT), "--host", "127.0.0.1",
        "-c", "4096", "-np", "1", "--no-webui", "--reasoning", "off", "-fa", "on"] + extra
t0 = time.time()
proc = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=open(ROOT / "bench" / f"server-{label}.log", "w"),
                        creationflags=0x08000000)


def post(body):
    req = urllib.request.Request(f"http://127.0.0.1:{PORT}/v1/chat/completions", json.dumps(body).encode(),
                                 {"Content-Type": "application/json"})
    start = time.time(); first = None; out = []
    with urllib.request.urlopen(req) as r:
        for line in r:
            line = line.decode().strip()
            if not line.startswith("data: ") or line == "data: [DONE]":
                continue
            d = json.loads(line[6:])
            if not d.get("choices"):
                continue
            c = d["choices"][0]["delta"].get("content")
            if c:
                if first is None: first = time.time()
                out.append(c)
    end = time.time()
    return "".join(out), (first or end) - start, end - start


try:
    while True:
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{PORT}/health").read(); break
        except Exception:
            if proc.poll() is not None: sys.exit(f"server died, see server-{label}.log")
            time.sleep(0.1)
    load = time.time() - t0

    def run(mode, text):
        return post({"messages": [{"role": "system", "content": prompts["base"] + "\n\n" + mode["instruction"]},
                                  {"role": "user", "content": f"<text>\n{text}\n</text>"}],
                     "stream": True, "temperature": 0.3, "max_tokens": 600, "cache_prompt": True})

    run(modes[0], "teste")  # warm-up
    rows, md = [], [f"# {label} ({model}) load={load:.1f}s args={' '.join(extra)}\n"]
    for i, text in enumerate(samples):
        for m in modes:
            out, ttft, total = run(m, text)
            rows.append((ttft, total))
            md.append(f"## s{i+1} {m['key']}  ttft={ttft:.2f}s total={total:.2f}s\n{out.strip()}\n")
    ttfts, totals = [r[0] for r in rows], [r[1] for r in rows]
    summary = (f"{label}: load {load:.1f}s | ttft med {statistics.median(ttfts):.2f}s | total med "
               f"{statistics.median(totals):.2f}s p90 {sorted(totals)[int(len(totals)*0.9)]:.2f}s max {max(totals):.2f}s")
    md.insert(1, summary + "\n")
    (ROOT / "bench" / f"out-{label}.md").write_text("\n".join(md), encoding="utf-8")
    print(summary)
finally:
    proc.kill()
