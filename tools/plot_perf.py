#!/usr/bin/env python3
"""Plot a PIL console performance CSV as a standalone SVG. No dependencies."""
import argparse
import csv
from html import escape
from pathlib import Path

PANELS = [
    ("Throughput · Msteps/s", [("Interval", "msteps_s"), ("Trailing average", "avg_msteps_s")]),
    ("Elapsed time · %", [(k.title(), k + "_pct") for k in ("run", "file", "draw", "cap", "wait", "other")]),
    ("Disk traffic · KiB/s", [("HD0 read", "hd0_read"), ("HD0 write", "hd0_write"),
                              ("HD1 read", "hd1_read"), ("HD1 write", "hd1_write"), ("CD read", "cd_read")]),
]
COLORS = ["#168b91", "#5933b5", "#c65612", "#3275c6", "#b12b64", "#586477"]


def plot(path, *, output=None):
    with path.open(encoding="utf-8") as f:
        # A concurrent writer may still be completing the last line.
        rows = list(csv.DictReader(line for line in f if line.endswith("\n")))
    if not rows:
        raise ValueError("No complete samples yet. Leave the monitor on for a few seconds.")
    times = [float(r["elapsed_s"]) for r in rows]
    spans = [float(r["interval_s"]) for r in rows]
    end = times[-1]
    panels = PANELS.copy()
    if "window_fps" in rows[0] and any(float(r["window_fps"] or 0) for r in rows):
        panels.append(("Window frames/s", [("Submitted", "window_fps")]))
        time_fields = [("Conversion", "convert_ms"), ("Submission", "submit_ms")]
        if "present_ms" in rows[0]:
            time_fields.append(("Present", "present_ms"))
        panels.append(("Window time · ms/interval", time_fields))
        if "dirty_pct" in rows[0] and any(r["dirty_pct"] for r in rows):
            panels.append(("Dirty rows · %", [("Dirty", "dirty_pct")]))
        if any(r["input_mean_ms"] for r in rows):
            panels.append(("Input to frame · ms", [("Mean", "input_mean_ms"), ("Maximum", "input_max_ms")]))
    for label, fields in [
        ("Bulk LFB · MiB/s", [("Fill", "lfb_fill_bytes"), ("Copy", "lfb_copy_bytes"),
                              ("Upload", "lfb_upload_bytes"), ("Skipped", "lfb_skipped_upload_bytes"),
                              ("Readback", "lfb_readback_bytes")]),
        ("Guest interrupts/s", [("PS/2 IRQ12", "ps2_irq12"), ("COM1 IRQ4", "com1_irq4")]),
    ]:
        if all(key in rows[0] for _, key in fields):
            panels.append((label, fields))
    height = 835 + (len(panels) - len(PANELS)) * 248
    svg = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1100 {height}" font-family="sans-serif" font-size="13" fill="#24334d">',
           '<rect width="100%" height="100%" fill="white"/>',
           f'<text x="30" y="32" font-size="19" font-weight="bold">PIL performance · {escape(path.name)}</text>']
    for panel, (title, fields) in enumerate(panels):
        top = 96 + panel * 248
        series = []
        for i, (name, key) in enumerate(fields):
            scale = 1024 if panel == 2 else 1024**2 if key.startswith("lfb_") else (
                1 if key in ("ps2_irq12", "com1_irq4") else None)
            values = [None if r[key] == "" else float(r[key]) / (scale * dt if scale else 1)
                      for r, dt in zip(rows, spans)]
            if any(v is not None for v in values):
                series.append((name, COLORS[i], values))
        peak = max((v for _, _, vs in series for v in vs if v is not None), default=0)
        limit = 100 if panel == 1 else peak * 1.05 or 1
        svg.append(f'<text x="30" y="{top-22}" font-size="16" font-weight="bold">{title}</text>')
        if not series:
            svg.append(f'<text x="300" y="{top-22}">No attached drives</text>')
        for j in range(5):
            y = top + 44 * j
            svg.append(f'<path d="M92 {y}H1060" stroke="#dbe3ec"/>'
                       f'<text x="82" y="{y+4}" text-anchor="end">{limit*(4-j)/4:.3g}</text>')
        for j in range(7):
            svg.append(f'<text x="{92+968*j/6}" y="{top+196}" text-anchor="middle">{end*j/6:.1f}</text>')
        for j, (name, color, values) in enumerate(series):
            x = 285 + 132 * j
            svg.append(f'<rect x="{x}" y="{top-32}" width="12" height="10" fill="{color}"/>'
                       f'<text x="{x+17}" y="{top-22}">{name}</text>')
            points = []
            last = None
            for t, dt, v in zip(times, spans, values):
                if v is None:
                    last = None
                    continue
                y = top + 176 * (1 - v / limit)
                if last is None or t - dt > last + 0.001:
                    points.append(f"M{92+968*(t-dt)/end:.2f} {y:.2f}")
                points.append(f"L{92+968*t/end:.2f} {y:.2f}")
                last = t
            svg.append(f'<path d="{" ".join(points)}" fill="none" stroke="{color}" stroke-width="1.8" stroke-linejoin="round"/>')
    svg.append(f'<text x="575" y="{height-13}" text-anchor="middle">Seconds since logging started</text></svg>')
    if output is None:
        output = path.with_suffix(".svg")
    if output == path:
        raise ValueError("Expected a CSV input file")
    output.write_text("\n".join(svg), encoding="utf-8")
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", nargs="?", type=Path, help="Defaults to the newest PILpc-perf or legacy PILdos-perf CSV here")
    source = parser.parse_args().csv
    try:
        if source is None:
            logs = (p for prefix in ("PILpc", "PILdos")
                    for p in Path.cwd().glob(f"{prefix}-perf-*.csv") if p.is_file())
            source = max(logs, key=lambda p: p.stat().st_mtime_ns, default=None)
        if source is None:
            parser.error("No PILpc-perf-*.csv or PILdos-perf-*.csv here. Turn on the live performance monitor in Diagnostics.")
        print(plot(source).resolve())
    except (OSError, ValueError, KeyError, TypeError, ZeroDivisionError, csv.Error) as exc:
        parser.error(f"Cannot plot {source}: {exc}")
