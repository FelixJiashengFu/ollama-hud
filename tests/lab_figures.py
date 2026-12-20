"""Regenerate scientific figures from Lab v1 exports. No network or model access.

Requires Matplotlib and NumPy. Source JSON must contain recomputed paired
summaries from the Lab. Run audit_lab.py first. Figures preserve every valid
pair and distinguish a measured zero acceptance from no proposed tokens.
"""

import argparse
import hashlib
import json
import statistics
from pathlib import Path

import matplotlib as mpl

mpl.use("Agg")
import numpy as np
from matplotlib import pyplot as plt
from matplotlib.lines import Line2D
from matplotlib.ticker import MaxNLocator, StrMethodFormatter

NAVY, INK, MUTED = "#102B3D", "#142F42", "#435969"
BLUE, RUST, TEAL, PURPLE = "#00649A", "#AF4600", "#006F5C", "#77468F"
GRID, PALE = "#D5E0E5", "#EEF4F5"
NAMES = {
    "copy": "Exact copy",
    "edit": "Change one number",
    "correction": "Spelling correction",
    "code": "Code refactor",
    "json": "Edit JSON",
    "markdown": "Edit Markdown",
    "summary": "Summarize",
    "translation": "Translate",
    "science": "Scientific writing",
    "free": "Free generation",
}
MUTATIONS = [0, 5, 10, 20, 40, 60, 80, 100]
ORDER = list(NAMES) + ["mutate_" + str(n) for n in MUTATIONS]
NAMES.update({f"mutate_{n}": f"Change {n}% of rows" for n in MUTATIONS})
STYLE = {
    "font.family": "DejaVu Sans",
    "font.size": 10,
    "text.color": INK,
    "axes.labelcolor": INK,
    "axes.edgecolor": GRID,
    "axes.spines.top": False,
    "axes.spines.right": False,
    "axes.titleweight": "bold",
    "xtick.color": MUTED,
    "ytick.color": MUTED,
    "axes.facecolor": "white",
    "figure.facecolor": "white",
    "svg.fonttype": "none",
    "svg.hashsalt": "ollama-hud-0.5",
    "axes.axisbelow": True,
    "legend.frameon": False,
    "axes.titlelocation": "left",
    "axes.titlepad": 12,
}


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def save(fig, out, stem, inputs, method):
    fig.canvas.draw()
    out.mkdir(parents=True, exist_ok=True)
    files = [out / (stem + ext) for ext in [".svg", ".png", ".manifest.json"]]
    if any(p.exists() for p in files):
        raise FileExistsError("Choose an empty output directory for " + stem)
    fig.savefig(files[0], metadata={"Date": None, "Title": stem, "Description": method})
    # Matplotlib can leave spaces after SVG path commands on each line.
    svg = files[0].read_text(encoding="utf-8")
    files[0].write_text(
        "\n".join(line.rstrip() for line in svg.splitlines()) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    fig.savefig(files[1], dpi=200, metadata={"Title": stem, "Description": method})
    manifest = {
        "figure": stem,
        "method": method,
        "sizes_inches": list(fig.get_size_inches()),
        "matplotlib": mpl.__version__,
        "numpy": np.__version__,
        "png_dpi": 200,
        "sources": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in inputs},
    }
    files[2].write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    plt.close(fig)


def titling(fig, section, title, subtitle, y=0.952):
    fig.text(
        0.038,
        y,
        "OLLAMA HUD    /    " + section,
        color=TEAL,
        weight="bold",
        fontsize=10,
    )
    fig.text(0.038, y - 0.053, title, weight="bold", fontsize=21, color=NAVY)
    fig.text(0.038, y - 0.092, subtitle, fontsize=10, color=MUTED)


def paired(path, out):
    e = read(path)
    pairs = e["summary"]["pairs"]
    by_task = {g["workload"]: g for g in e["summary"]["comparisons"]}
    labels = [k for k in ORDER if k in by_task]
    if not labels or len(by_task) != len(e["summary"]["comparisons"]):
        raise ValueError("Expected one matched setting per workload")
    fig = plt.figure(figsize=(12, 9.7))
    model = e["models"][0]
    ctx = e["config"]["contexts"][0]
    fig.text(0.038, 0.952, "OLLAMA HUD    /    PAIRED INFERENCE", color=TEAL, weight="bold")
    fig.text(
        0.038,
        0.902,
        "When does N-gram drafting save time?",
        fontsize=22,
        weight="bold",
        color=NAVY,
    )
    fig.text(
        0.038,
        0.862,
        f"{model}   ·   {e['hardware']['gpu']}   ·   {ctx:,} context   ·   {e['config']['max_tokens']} output cap   ·   {len(pairs)} measured pairs",
        color=MUTED,
        fontsize=11,
    )
    ax = fig.add_axes([0.216, 0.132, 0.468, 0.663])
    limit = max([1.0] + [p["speedup"] for p in pairs]) * 1.06
    ax.set(xlim=(0, limit), ylim=(len(labels) - 0.4, -0.7))
    ax.axvspan(0, 1, color="#FFF4EB", zorder=-3)
    ax.axvline(1, color=INK, lw=1.1, ls=(0, (4, 3)))
    ax.set_yticks(range(len(labels)), labels=[NAMES[k] for k in labels])
    ax.tick_params(axis="y", length=0, pad=13)
    ax.xaxis.set_major_locator(MaxNLocator(nbins=9, steps=[1, 2, 2.5, 5, 10]))
    ax.xaxis.set_major_formatter(StrMethodFormatter("{x:g}×"))
    ax.grid(axis="x", lw=0.5, color=GRID)
    ax.set_xlabel("Wall-clock speedup   ·   OFF time / ON time", labelpad=10)
    ax.spines["left"].set_visible(False)
    for x, text in [(1.06, "Median"), (1.30, "Acceptance"), (1.53, "Pairs")]:
        ax.text(
            x,
            1.035,
            text,
            transform=ax.transAxes,
            ha="center",
            weight="bold",
            fontsize=9,
        )
    ax.text(
        0.0,
        1.035,
        "Individual pairs and median",
        transform=ax.transAxes,
        weight="bold",
        fontsize=9,
    )
    for idx, label in enumerate(labels):
        g = by_task[label]
        values = [p["speedup"] for p in pairs if p["workload"] == label]
        if label == "mutate_0":
            ax.axhline(idx - 0.5, xmin=-0.38, xmax=1.59, lw=1, color=GRID, clip_on=False)
        mid = statistics.median(values)
        col = TEAL if mid >= 1 else RUST
        ax.plot([min(values), max(values)], [idx, idx], color="#7D919B", lw=1.3)
        ax.scatter(
            values,
            [idx] * len(values),
            s=23,
            edgecolor="#465F71",
            facecolor="white",
            lw=0.85,
            zorder=3,
        )
        ax.scatter(
            [mid],
            [idx],
            marker="D",
            color=col,
            edgecolor="white",
            zorder=4,
            s=43,
            lw=0.7,
        )
        acc = g.get("weighted_acceptance_pct")
        missing = "No draft" if g.get("no_draft") == len(values) else "N/A"
        for x, text in [
            (1.06, f"{mid:.2f}×"),
            (1.30, missing if acc is None else f"{acc:.1f}%"),
            (1.53, str(len(values))),
        ]:
            ax.text(
                x,
                idx,
                text,
                ha="center",
                va="center",
                transform=ax.get_yaxis_transform(),
                color=col if x == 1.06 else INK,
                weight="bold" if x == 1.06 else "normal",
                fontsize=9.5,
            )
    fig.text(
        0.038,
        0.045,
        "Diamonds show medians. Open circles are individual runs. Identical values can overlap. The line spans the observed range.",
        fontsize=9,
        color=MUTED,
    )
    fig.text(
        0.038,
        0.023,
        "Acceptance pools tokens. The shaded region indicates a slowdown. A speedup can include a truncated or incorrect answer.",
        fontsize=9,
        color=MUTED,
    )
    save(
        fig,
        out,
        "paired-workloads",
        [path],
        "Every matched pair; median of per-pair wall ratios and observed range. Zero proposals have no acceptance rate.",
    )


def scales(paths, out):
    fig = plt.figure(figsize=(12, 6.9))
    titling(
        fig,
        "MEASURED PAIRS",
        "Acceptance and speedup across model sizes",
        "Each point represents one matched pair with at least one proposed token. The dashed line marks equal latency.",
    )
    palette = [(BLUE, "o"), (PURPLE, "s"), (TEAL, "^"), (RUST, "D")]
    data = [read(p) for p in paths]
    maximum = max(
        [1]
        + [
            p["speedup"]
            for e in data
            for p in e["summary"]["pairs"]
            if p.get("acceptance_pct") is not None
        ]
    )
    minimum = min(
        [1]
        + [
            p["speedup"]
            for e in data
            for p in e["summary"]["pairs"]
            if p.get("acceptance_pct") is not None
        ]
    )
    log = maximum / minimum > 12
    gs = fig.add_gridspec(1, len(data), left=0.08, right=0.972, bottom=0.218, top=0.75, wspace=0.23)
    for i, e in enumerate(data):
        ax = fig.add_subplot(gs[0, i])
        pairs = e["summary"]["pairs"]
        missing = sum(p.get("proposed") is None for p in pairs)
        absent = sum(p.get("proposed") == 0 for p in pairs)
        for j in range(4):

            def family(k):
                if k.startswith("mutate_"):
                    return 3
                if k in ["copy", "edit", "correction"]:
                    return 0
                if k in ["code", "json", "markdown"]:
                    return 1
                return 2

            known = [
                p
                for p in pairs
                if family(p["workload"]) == j and p.get("acceptance_pct") is not None
            ]
            ax.scatter(
                [p["acceptance_pct"] for p in known],
                [p["speedup"] for p in known],
                marker=palette[j][1],
                facecolor="none",
                edgecolor=palette[j][0],
                alpha=0.84,
                lw=1.4,
                s=42,
                zorder=4,
            )
        model = e["models"][0].replace("qwen3:", "Qwen3 ").replace("-q4_K_M", "")
        ax.set_title(model, fontsize=12, pad=28)
        ax.text(
            0,
            1.035,
            f"{len(pairs) - missing - absent} plotted  ·  {absent} no draft  ·  {missing} unknown",
            transform=ax.transAxes,
            fontsize=8.6,
            color=MUTED,
        )
        ax.axhline(1, ls="--", lw=1, color=NAVY)
        ax.set_xlim(-4, 104)
        ax.set_xticks([0, 25, 50, 75, 100])
        ax.set_xlabel("Draft acceptance (%)", labelpad=9)
        if not i:
            ax.set_ylabel("Wall-clock speedup" + (" (log₂ scale)" if log else ""), labelpad=8)
        if log:
            ax.set_yscale("log", base=2)
            ax.set_ylim(minimum / 1.19, maximum * 1.19)
        else:
            ax.set_ylim(0, maximum * 1.08)
        ax.yaxis.set_major_formatter(StrMethodFormatter("{x:g}×"))
        ax.grid(color=GRID, lw=0.65)
    handles = [
        Line2D(
            [0],
            [0],
            label=name,
            marker=mk,
            color=col,
            markerfacecolor="none",
            linestyle="None",
            markeredgewidth=1.4,
            markersize=7,
        )
        for (col, mk), name in zip(
            palette,
            [
                "Copy & correction",
                "Code & structured edits",
                "Open tasks",
                "Controlled edits",
            ],
        )
    ]
    fig.legend(
        handles=handles,
        ncols=4,
        loc="lower center",
        bbox_to_anchor=(0.5, 0.072),
        fontsize=10,
    )
    fig.text(
        0.038,
        0.035,
        "Repeated outputs may overlap. Absence of proposals is separate from a 0% acceptance rate. Points do not establish causality.",
        color=MUTED,
        fontsize=9,
    )
    save(
        fig,
        out,
        "acceptance-by-size",
        paths,
        "One point per valid pair with proposals; no fitted line or extrapolation. Common speedup scale; see axes for scale type.",
    )


def sustained(path, out):
    e = read(path)
    rows = e["records"]
    t0 = min(r["started_ms"] for r in rows if r.get("started_ms") is not None)
    minutes = [(r.get("started_ms", t0) - t0) / 60000 for r in rows]
    fig = plt.figure(figsize=(12, 8.5))
    titling(
        fig,
        "SUSTAINED RUN",
        "Warm requests over time",
        f"{e['models'][0]}   ·   {e['hardware']['gpu']}   ·   {e['summary']['succeeded']} / {len(rows)} successful requests   ·   one sample per request",
    )
    gs = fig.add_gridspec(4, 1, left=0.165, right=0.97, top=0.795, bottom=0.126, hspace=0.32)
    for i, (key, label, color) in enumerate(
        [
            ("decode_tps", "Decode\n(tok/s)", BLUE),
            ("ttft_ms", "First text\n(ms)", PURPLE),
            ("peak_memory_mib", "Runner RSS\n(MiB)", TEAL),
            ("gpu_temp_c", "GPU peak\n(°C)", RUST),
        ]
    ):
        ax = fig.add_subplot(gs[i])
        values = [
            r.get(key) if r["status"] == "ok" and r.get(key) is not None else np.nan for r in rows
        ]
        ax.plot(minutes, values, lw=0.95, color=color, marker=".", ms=4, markeredgewidth=0)
        ax.set_ylabel(label, rotation=0, ha="right", va="center", labelpad=22)
        ax.set_xlim(0, max(0.1, max(minutes), e["config"]["duration_s"] / 60))
        if (
            key == "peak_memory_mib"
            and np.isfinite(values).any()
            and np.nanmax(values) - np.nanmin(values) < 5
        ):
            center = float(np.nanmedian(values))
            ax.set_ylim(max(0, center - 3), center + 3)
        ax.grid(color=GRID, lw=0.55)
        ax.yaxis.set_major_locator(MaxNLocator(nbins=4))
        ax.ticklabel_format(useOffset=False)
        if i < 3:
            ax.tick_params(axis="x", labelbottom=False)
        else:
            ax.set_xlabel("Minutes since the first measured request")
    fig.text(
        0.038,
        0.036,
        "Gaps indicate missing readings. Sampled process working set excludes GPU memory. The shared device temperature is not a throttling flag.",
        fontsize=9,
        color=MUTED,
    )
    save(
        fig,
        out,
        "sustained-8b",
        [path],
        "One reading per request on its start time; missing values break the line. Separate y scales, no smoothing.",
    )


def input_cost(path, out):
    """Plot elapsed time and paired ratios on distinct, aligned scales."""
    e = read(path)
    rows = {r["id"]: r for r in e["records"]}
    series = []
    for g in e["summary"]["comparisons"]:
        pairs = [p for p in e["summary"]["pairs"] if p["workload"] == g["workload"]]
        if len(pairs) != g["n"] or not all(
            p.get("on_quality") and p.get("off_quality") and p.get("same_text") for p in pairs
        ):
            raise ValueError("Use one complete validated stratum per input size")
        a = [rows[p["off_id"]] for p in pairs]
        b = [rows[p["on_id"]] for p in pairs]
        sizes = {r["prompt_tokens"] for r in a + b}
        if len(sizes) != 1:
            raise ValueError("Input sizes vary inside one stratum")
        series.append((sizes.pop(), g, a, b))
    series.sort(key=lambda s: s[0])
    rates = {p["acceptance_pct"] for p in e["summary"]["pairs"]}
    hashes = {r["output_hash"] for r in rows.values()}
    if len(rates) != 1 or len(hashes) != 1 or len(series) != 4 or len(e["models"]) != 1:
        raise ValueError("Expected four input sizes and constant acceptance and output")
    fig = plt.figure(figsize=(12, 7.0))
    fig.text(
        0.046,
        0.941,
        "OLLAMA HUD    /    INPUT LENGTH",
        weight="bold",
        fontsize=10,
        color=TEAL,
    )
    fig.text(
        0.046,
        0.872,
        "Same acceptance, different speedup",
        weight="bold",
        fontsize=22,
        color=NAVY,
    )
    fig.text(
        0.046,
        0.819,
        f"{e['models'][0]}   ·   {e['hardware']['gpu']}   ·   {e['config']['contexts'][0]:,} context   ·   {len(rows)} identical, validated JSON answers   ·   {rates.pop():.2f}% acceptance",
        fontsize=11,
        color=MUTED,
    )
    left = fig.add_axes([0.16, 0.211, 0.342, 0.477])
    right = fig.add_axes([0.631, 0.211, 0.321, 0.477])
    for ax, heading in [
        (left, "Time to complete the same edit"),
        (right, "Speedup over drafting off"),
    ]:
        ax.set_ylim(3.53, -0.54)
        ax.set_yticks(range(4))
        ax.tick_params(axis="y", length=0, pad=13)
        ax.spines["left"].set_visible(False)
        ax.text(
            0,
            1.115,
            heading,
            fontsize=12,
            weight="bold",
            color=NAVY,
            transform=ax.transAxes,
        )
        ax.grid(axis="x", lw=0.65, color=GRID, zorder=-3)
        ax.set_axisbelow(True)
        for ix in range(3):
            ax.axhline(ix + 0.5, color=GRID, lw=0.65, zorder=-2)
    left.set_yticklabels([f"{n:,} tokens" for n, _, _, _ in series], weight="bold", color=INK)
    right.set_yticklabels([])
    xmax = max(g["off_ms"]["median"] for _, g, _, _ in series) * 1.23
    left.set_xlim(0, xmax)
    left.xaxis.set_major_locator(MaxNLocator(5, steps=[1, 2, 5, 10]))
    left.xaxis.set_major_formatter(StrMethodFormatter("{x:,.0f}"))
    left.set_xlabel("Median elapsed time (ms)", labelpad=10)
    left.text(0, 1.04, "OFF", color=BLUE, transform=left.transAxes, weight="bold", fontsize=10)
    left.text(
        0.126,
        1.04,
        "ON",
        color=TEAL,
        transform=left.transAxes,
        weight="bold",
        fontsize=10,
    )
    left.text(0.256, 1.04, "|   First text", color=INK, transform=left.transAxes, fontsize=10)
    right.text(
        0,
        1.04,
        "●  Wall time",
        color=TEAL,
        transform=right.transAxes,
        weight="bold",
        fontsize=10,
    )
    right.text(
        0.437,
        1.04,
        "◇  Decode rate",
        color=PURPLE,
        transform=right.transAxes,
        weight="bold",
        fontsize=10,
    )
    highs = [g[key]["max"] for _, g, _, _ in series for key in ("speedup", "throughput_speedup")]
    right.set_xlim(0.8, max(3.34, max(highs) + 0.4))
    right.set_xticks([1, 1.5, 2, 2.5, 3])
    right.xaxis.set_major_formatter(StrMethodFormatter("{x:g}×"))
    right.axvline(1, color=NAVY, ls="--", lw=1.2)
    right.set_xlabel("Median of matched ratios", labelpad=10)
    for i, (_, g, a, b) in enumerate(series):
        for arm, records, offset, color in [
            ("off", a, -0.175, BLUE),
            ("on", b, 0.175, TEAL),
        ]:
            width = g[arm + "_ms"]["median"]
            left.barh(i + offset, width, height=0.265, color=color, alpha=0.92)
            ttft = statistics.median(r["ttft_ms"] for r in records)
            left.vlines(ttft, i + offset - 0.165, i + offset + 0.165, lw=1.9, color=NAVY)
            left.text(
                width + 75,
                i + offset,
                f"{width:,.0f}",
                color=color,
                va="center",
                fontsize=9.6,
                weight="bold",
            )
        for field, marker, color in [
            ("speedup", "o", TEAL),
            ("throughput_speedup", "D", PURPLE),
        ]:
            stat = g[field]
            lo, hi = stat["min"], stat["max"]
            val = stat["median"]
            right.hlines(i, lo, hi, color=color, lw=1.6)
            right.scatter(
                [val],
                [i],
                marker=marker,
                s=52,
                edgecolor=color,
                facecolor="white" if marker == "D" else color,
                lw=1.8,
                zorder=4,
            )
            label_left = field == "speedup" and val > 2
            right.text(
                lo - 0.09 if label_left else hi + 0.09,
                i,
                f"{val:.2f}×",
                color=color,
                va="center",
                ha="right" if label_left else "left",
                weight="bold",
                fontsize=10,
            )
    fig.text(
        0.046,
        0.074,
        "Bars show separate medians for drafting off and on. Vertical marks show median time to first text. Each group has six pairs.",
        color=MUTED,
        fontsize=9.6,
    )
    fig.text(
        0.046,
        0.038,
        "Thin lines span observed ratio ranges. Preprocessing a longer input takes up more of the request, even when decoding stays faster.",
        color=MUTED,
        fontsize=9.6,
    )
    save(
        fig,
        out,
        "input-cost",
        [path],
        "Measured prompt tokens, median wall time and first text, compared with per-pair wall and decode ratios. Whiskers indicate observed ranges.",
    )


def format_control(path, out):
    """Keep the exact validator fixed and expose the six OFF/ON ratios per row."""
    e = read(path)
    groups = {g["workload"]: g for g in e["summary"]["comparisons"]}
    tasks = ["copy", "strict_copy", "edit", "strict_edit"]
    rows = {r["id"]: r for r in e["records"]}
    if len(groups) != 4 or set(groups) != set(tasks) or len(e["models"]) != 1:
        raise ValueError("Expected one group for each original and plain-text prompt")
    fig = plt.figure(figsize=(12.3, 6.25))
    fig.text(
        0.044,
        0.934,
        "OLLAMA HUD    /    OUTPUT VALIDATION",
        weight="bold",
        fontsize=10,
        color=TEAL,
    )
    fig.text(
        0.044,
        0.859,
        "Does the faster answer match the requested text?",
        weight="bold",
        fontsize=21,
        color=NAVY,
    )
    fig.text(
        0.044,
        0.797,
        f"{e['models'][0]}   ·   {e['hardware']['gpu']}   ·   {e['config']['contexts'][0]:,} context   ·   {e['config']['max_tokens']} token cap   ·   6 paired runs per prompt",
        fontsize=10.8,
        color=MUTED,
    )
    ax = fig.add_axes([0.043, 0.221, 0.915, 0.452])
    ax.set_xlim(0, 1)
    ax.set_ylim(3.5, -0.5)
    ax.axis("off")
    for x, label in [
        (0.003, "Prompt"),
        (0.236, "Exact match"),
        (0.39, "Acceptance"),
        (0.539, "Paired wall speedup"),
    ]:
        ax.text(x, -0.78, label, color=NAVY, weight="bold", fontsize=11.4)
    xmax = max(2, int(np.ceil(max(p["speedup"] for p in e["summary"]["pairs"]))) + 1)

    def scale(n):
        return 0.54 + 0.43 * n / xmax

    for i in range(5):
        ax.axhline(i - 0.5, color=GRID, lw=1.15 if i % 2 == 0 else 0.6, zorder=0)
    for mark in range(0, xmax + 1, 1 if xmax <= 8 else 2):
        ax.axvline(
            scale(mark),
            lw=1.1 if mark == 1 else 0.6,
            color=MUTED if mark == 1 else GRID,
            ls="--" if mark == 1 else "-",
            zorder=0,
        )
        ax.text(scale(mark), 3.82, f"{mark}×", color=MUTED, ha="center", fontsize=9)
    labels = [
        "Copy · original",
        "Copy · plain text",
        "Edit · original",
        "Edit · plain text",
    ]
    for i, w in enumerate(tasks):
        g = groups[w]
        pairs = sorted(
            [p for p in e["summary"]["pairs"] if p["workload"] == w],
            key=lambda p: p["round"],
        )
        if len(pairs) != 6 or g["n"] != 6:
            raise ValueError("Expected six valid pairs per prompt")
        checks = [rows[p[k]]["quality"] for p in pairs for k in ("off_id", "on_id")]
        if not all(
            isinstance(q.get("exact"), bool) and q.get("validator") == "exact_text_v1"
            for q in checks
        ):
            raise ValueError("Missing strict text comparison")
        good = sum(q["exact"] for q in checks)
        hue = TEAL if good == len(checks) else RUST
        ax.text(0.003, i, labels[i], weight="bold", fontsize=11.7, va="center")
        ax.text(
            0.236,
            i,
            f"{good} / {len(checks)}",
            color=hue,
            weight="bold",
            fontsize=12,
            va="center",
        )
        ax.text(
            0.39,
            i,
            f"{g['weighted_acceptance_pct']:.2f}%",
            color=INK,
            fontsize=11.7,
            va="center",
        )
        ratios = [p["speedup"] for p in pairs]
        mid = statistics.median(ratios)
        for j, v in enumerate(ratios):
            ax.scatter(
                scale(v),
                i + 0.088 * (j - 2.5),
                marker="o" if i % 2 else "s",
                s=23,
                color=hue,
                edgecolor="white",
                lw=0.5,
                zorder=4,
            )
        ax.text(
            scale(max(ratios)) + 0.016,
            i,
            f"{mid:.3f}×",
            color=hue,
            weight="bold",
            va="center",
            fontsize=11,
        )
    fig.text(
        0.044,
        0.092,
        "Each symbol is one OFF/ON pair. Labels show the median ratio. Acceptance pools draft counts. Exact checks include both arms.",
        color=MUTED,
        fontsize=9.6,
    )
    fig.text(
        0.044,
        0.041,
        "The plain-text instruction specifies LF separators and no trailing spaces. Both prompts use the same strict validator for each task.",
        color=MUTED,
        fontsize=9.6,
    )
    save(
        fig,
        out,
        "format-control",
        [path],
        "Exact text validation, ratio of total accepted to proposed, and six individual OFF/ON elapsed-time ratios per prompt with their median.",
    )


def edit_sweep(path, out):
    """Display a variable denominator and a measured time ratio for each task."""
    e = read(path)
    by_id = {r["id"]: r for r in e["records"]}
    pairs = e["summary"]["pairs"]
    groups = {g["workload"]: g for g in e["summary"]["comparisons"]}
    series = []
    for edit in MUTATIONS:
        task = f"plain_{edit}"
        group = groups[task]
        block = [p for p in pairs if p["workload"] == task]
        if len(block) != 6 or group["n"] != 6 or any(p["proposed"] is None for p in block):
            raise ValueError("Six measured pairs required at every edit fraction")
        if any(by_id[p["on_id"]]["edit_pct"] != edit for p in block):
            raise ValueError("Edit fraction mismatch")
        if len({(p["accepted"], p["proposed"]) for p in block}) != 1:
            raise ValueError("Use a distribution chart for variable counts")
        series.append((edit, group, block))
    checks = [r["quality"]["exact"] for r in by_id.values()]
    if len(checks) != 96 or len(e["models"]) != 1:
        raise ValueError("Unexpected study dimensions")
    fig = plt.figure(figsize=(12.5, 7.1))
    fig.text(
        0.045,
        0.945,
        "OLLAMA HUD    /    CONTROLLED EDITS",
        color=TEAL,
        weight="bold",
        fontsize=10,
    )
    fig.text(
        0.045,
        0.878,
        "A higher acceptance rate can hide fewer accepted tokens",
        color=NAVY,
        weight="bold",
        fontsize=20,
    )
    fig.text(
        0.045,
        0.826,
        f"{e['models'][0]}   ·   {e['hardware']['gpu']}   ·   20 lines   ·   {sum(checks)}/{len(checks)} exact outputs   ·   six OFF/ON pairs per edit fraction",
        fontsize=11,
        color=MUTED,
    )
    left = fig.add_axes([0.112, 0.19, 0.326, 0.508])
    middle = fig.add_axes([0.485, 0.19, 0.166, 0.508])
    right = fig.add_axes([0.712, 0.19, 0.237, 0.508])
    for ax, heading in [
        (left, "Draft tokens per request"),
        (middle, "Acceptance"),
        (right, "Wall speedup"),
    ]:
        ax.set_ylim(7.52, -0.52)
        ax.set_yticks(range(8))
        ax.set_yticklabels([])
        ax.tick_params(axis="y", length=0, pad=15)
        ax.spines["left"].set_visible(False)
        ax.text(
            0,
            1.113,
            heading,
            fontsize=12,
            weight="bold",
            color=NAVY,
            transform=ax.transAxes,
        )
        ax.grid(axis="x", lw=0.6, color=GRID)
        for y in range(7):
            ax.axhline(y + 0.5, lw=0.6, color=GRID, zorder=-2)
    left.set_yticklabels([str(x) + "%" for x in MUTATIONS], weight="bold", color=INK)
    left.text(
        -0.21,
        1.113,
        "Edited",
        weight="bold",
        color=NAVY,
        fontsize=11,
        transform=left.transAxes,
    )
    left.text(0, 1.035, "Accepted", color=TEAL, weight="bold", transform=left.transAxes)
    left.text(0.25, 1.035, "Rejected", color=RUST, weight="bold", transform=left.transAxes)
    left.text(0.51, 1.035, "Accepted / proposed", color=MUTED, transform=left.transAxes)
    top = max(p["proposed"] for p in pairs)
    left.set_xlim(0, top * 1.44)
    left.set_xticks([0, top / 3, 2 * top / 3, top])
    middle.set_xlim(0, 101)
    middle.set_xticks([0, 50, 100], labels=["0%", "50%", "100%"])
    xmax = max(p["speedup"] for p in pairs) * 1.27
    right.set_xlim(0, xmax)
    right.set_xticks(range(int(xmax) + 1))
    right.xaxis.set_major_formatter(StrMethodFormatter("{x:.0f}×"))
    right.axvline(1, color=MUTED, ls="--", lw=1)
    for i, (edit, g, block) in enumerate(series):
        a, n = block[0]["accepted"], block[0]["proposed"]
        if n:
            left.barh(i, a, color=TEAL, height=0.42)
            left.barh(i, n - a, left=a, color=RUST, height=0.42)
            pct = g["weighted_acceptance_pct"]
            middle.scatter([pct], [i], s=40, color=PURPLE, marker="D", zorder=3)
            middle.text(
                pct - 7 if pct >= 55 else pct + 7,
                i,
                f"{pct:.1f}%",
                color=PURPLE,
                va="center",
                ha="right" if pct >= 55 else "left",
                weight="bold",
            )
        else:
            middle.text(50, i, "N/A", color=MUTED, ha="center", va="center", weight="bold")
        left.text(
            n + top * 0.033,
            i,
            f"{a} / {n}" if n else "0 / 0    No proposals",
            va="center",
            weight="bold",
        )
        values = [p["speedup"] for p in block]
        right.hlines(i, min(values), max(values), color=BLUE, zorder=2)
        right.scatter(
            values,
            np.linspace(i - 0.15, i + 0.15, 6),
            s=14,
            edgecolors=BLUE,
            facecolors="white",
            lw=0.9,
            zorder=3,
        )
        mid = g["speedup"]["median"]
        right.scatter([mid], [i], marker="D", color=BLUE, s=31, zorder=4)
        right.text(
            max(values) + xmax * 0.045,
            i,
            f"{mid:.3f}×",
            va="center",
            weight="bold",
            color=BLUE,
        )
    fig.text(
        0.045,
        0.079,
        "The requested fraction specifies how many rows change from red to blue. Draft counts were identical across all six ON repeats in each row.",
        fontsize=9.7,
        color=MUTED,
    )
    fig.text(
        0.045,
        0.036,
        "Acceptance divides accepted by proposed tokens. Circles show individual elapsed-time ratios and diamonds show their median. No universal threshold is implied.",
        fontsize=9.4,
        color=MUTED,
    )
    save(
        fig,
        out,
        "controlled-edits",
        [path],
        "Eight fixed 20-row edits. Observed per-request draft counts, acceptance and all measured paired speedups.",
    )


def native_matches(paths, out):
    """Two independent runs of the same complete tasks with different N."""
    studies = [read(p) for p in paths]
    parameters = []
    for n, study in zip((6, 12), studies):
        cfg = study["config"]
        if (
            cfg["backend"] != "llama-server"
            or cfg["ngram_m"] != 16
            or cfg["ngram_n"] != n
            or cfg["ngram_hits"] != 1
        ):
            raise ValueError("Expected native 6/16 and 12/16 runs with one required match")
        checks = study["records"]
        if len(checks) != 96 or not all(
            r["quality"]["exact"] and r["decoded"] == 140 and r["verified"] for r in checks
        ):
            raise ValueError("Expected 96 verified, exact 140-token results per setting")
        parameters.append({k: v for k, v in cfg.items() if k not in ("name", "ngram_n")})
    if (
        parameters[0] != parameters[1]
        or studies[0]["hardware"]["fingerprint"] != studies[1]["hardware"]["fingerprint"]
    ):
        raise ValueError("Mismatched controls")
    for a, b in zip(studies[0]["records"], studies[1]["records"]):
        for k in (
            "digest",
            "workload",
            "round",
            "arm",
            "output_hash",
            "prompt_hash",
            "prompt_tokens",
            "cached_tokens",
        ):
            if a[k] != b[k]:
                raise ValueError("Different task evidence: " + k)
    fig = plt.figure(figsize=(13, 7.2))
    fig.text(
        0.042,
        0.941,
        "OLLAMA HUD    /    MATCH LENGTH",
        color=TEAL,
        weight="bold",
        fontsize=10,
    )
    fig.text(
        0.042,
        0.875,
        "The cost of shorter matches depends on the edit",
        color=NAVY,
        weight="bold",
        fontsize=21.5,
    )
    fig.text(
        0.042,
        0.82,
        f"{studies[0]['models'][0]}   ·   {studies[0]['hardware']['gpu']}   ·   native llama-server   ·   16-token draft cap   ·   192 exact outputs of 140 tokens each",
        color=MUTED,
        fontsize=10.6,
    )
    ax = fig.add_axes([0.084, 0.242, 0.403, 0.443])
    tab = fig.add_axes([0.535, 0.232, 0.434, 0.475])
    ax.set_xlim(-4, 105)
    ax.set_ylim(0.45, 4.4)
    ax.set_xticks(MUTATIONS)
    ax.xaxis.set_major_formatter(StrMethodFormatter("{x:.0f}"))
    ax.yaxis.set_major_formatter(StrMethodFormatter("{x:.1f}×"))
    ax.set_yticks([0.5, 1, 1.5, 2, 2.5, 3, 3.5, 4])
    ax.grid(axis="y", color=GRID, lw=0.75)
    ax.axhspan(0.45, 1, color="#FBF2EA")
    ax.axhline(1, lw=1.25, color=NAVY, ls="--")
    ax.set_xlabel("Requested rows changed (%)", labelpad=8)
    ax.set_ylabel("Wall speedup   ·   OFF / ON", labelpad=7)
    tab.set_xlim(0, 1)
    tab.set_ylim(7.57, -0.57)
    tab.axis("off")
    for i in range(9):
        tab.axhline(i - 0.5, color=GRID, lw=0.72)
    tab.text(0.009, -0.85, "Edits", weight="bold", color=MUTED, fontsize=10)
    for i, v in enumerate(MUTATIONS):
        tab.text(0.009, i, f"{v}%", va="center", weight="bold")
    for ix, (study, color, marker) in enumerate(zip(studies, [RUST, BLUE], ["o", "D"])):
        n = study["config"]["ngram_n"]
        tab.text(
            0.149 + 0.422 * ix,
            -1.47,
            f"Match {n}",
            weight="bold",
            fontsize=11.2,
            color=color,
        )
        tab.text(
            0.149 + 0.422 * ix,
            -0.85,
            "Accepted / proposed",
            weight="bold",
            color=MUTED,
            fontsize=8.4,
        )
        tab.text(0.416 + 0.422 * ix, -0.85, "Wall", weight="bold", color=MUTED, fontsize=9.5)
        stats = []
        for i, pct in enumerate(MUTATIONS):
            pairs = [p for p in study["summary"]["pairs"] if p["workload"] == f"plain_{pct}"]
            totals = {(p["accepted"], p["proposed"]) for p in pairs}
            if len(pairs) != 6 or len(totals) != 1:
                raise ValueError("A single count per row requires six identical readings")
            a, b = totals.pop()
            ratios = [p["speedup"] for p in pairs]
            mid = statistics.median(ratios)
            stats.append(mid)
            ax.vlines(pct, min(ratios), max(ratios), color=color, linewidth=1.3, alpha=0.85)
            ax.scatter(
                [pct] * 6,
                ratios,
                s=18,
                marker=marker,
                edgecolor=color,
                facecolor="white",
                lw=0.9,
                zorder=3,
            )
            tab.text(
                0.149 + 0.422 * ix,
                i,
                f"{a} / {b}",
                va="center",
                color=INK,
                fontsize=10.2,
            )
            tab.text(
                0.416 + 0.422 * ix,
                i,
                f"{mid:.3f}×",
                va="center",
                weight="bold",
                color=color,
                fontsize=10,
            )
        ax.plot(
            MUTATIONS,
            stats,
            color=color,
            marker=marker,
            ls="--" if ix == 0 else "-",
            ms=6,
            lw=1.4,
            label=f"Match {n} tokens",
            zorder=4,
        )
    ax.legend(
        loc="lower left",
        bbox_to_anchor=(-0.016, 1.06),
        ncol=2,
        borderaxespad=0,
        fontsize=10.5,
    )
    fig.text(
        0.042,
        0.107,
        "Each symbol on the line is a median of six paired ratios. Thin verticals span observed ranges. Counts per ON request were constant within each setting.",
        color=MUTED,
        fontsize=9.3,
    )
    fig.text(
        0.042,
        0.063,
        "At match length 12, changing 20% and 80% of rows both gave 100% acceptance, with 96 and 16 accepted tokens respectively. Zero proposals imply no rate.",
        color=MUTED,
        fontsize=9.3,
    )
    save(
        fig,
        out,
        "native-matches",
        paths,
        "Native 6 vs 12 matching tokens at a fixed 16-token draft cap. Paired medians and ranges, verified identical outputs across configurations.",
    )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--main", type=Path, required=True)
    parser.add_argument("--by-size", type=Path, nargs="+")
    parser.add_argument("--stress", type=Path)
    parser.add_argument("--input-sweep", type=Path)
    parser.add_argument("--format-control", type=Path)
    parser.add_argument("--edit-sweep", type=Path)
    parser.add_argument("--lookup-pair", type=Path, nargs=2)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    with plt.rc_context(STYLE):
        paired(args.main, args.out)
        if args.by_size:
            scales(args.by_size, args.out)
        if args.stress:
            sustained(args.stress, args.out)
        if args.input_sweep:
            input_cost(args.input_sweep, args.out)
        if args.format_control:
            format_control(args.format_control, args.out)
        if args.edit_sweep:
            edit_sweep(args.edit_sweep, args.out)
        if args.lookup_pair:
            native_matches(args.lookup_pair, args.out)


if __name__ == "__main__":
    main()
