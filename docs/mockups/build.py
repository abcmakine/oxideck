# SPDX-License-Identifier: GPL-3.0-or-later
"""Builds the static configurator mockups (docs/configurator-design.md).

Each page is written as one self-contained HTML file: inline CSS from
OxiDeck's theme tokens (copied from ui/style.css), no scripts except the
theme toggle, no external fetches. Run: python docs/mockups/build.py
"""
import pathlib

OUT = pathlib.Path(__file__).parent

# Theme tokens, copied from ui/style.css (:root and [data-theme="light"]).
TOKENS = """
:root{--bg-0:#0B0F14;--bg-1:#141A21;--bg-2:#1F2A36;--bg-3:#232E3B;--line:#253041;--line-soft:#1C2530;--rule:1px;
--text:#E6EDF3;--text-dim:#A3AFBE;--accent:#3DD6F5;--on-accent:#0B0F14;--accent-soft:rgba(61,214,245,.14);
--ok:#2FBF71;--ok-fg:#3CCB7E;--ok-bg:#0F2E20;--warn:#F5A524;--warn-fg:#F5A524;--warn-bg:#3A2A0A;
--bad:#FF6B6B;--bad-fg:#FF8A8A;--bad-bg:#3D1416;--on-bad:#0B0F14;--on-warn:#0B0F14;
--sky:#2C5F8F;--earth:#6B4F2E;--horizon:#E6EDF3;--grid-fine:#1A222C;--grid-major:#2C3948;
--c-1:#E6EDF3;--c-2:#6EA8FE;--c-3:#D4B483;--c-4:#B39DDB;
--font:"Segoe UI","Inter",system-ui,sans-serif;--mono:"JetBrains Mono","Cascadia Mono","Consolas",ui-monospace,monospace;
--fs-1:14px;--fs-2:16px;--fs-3:18px;--fs-4:24px;--fs-5:32px;--fs-alert:28px;--w-label:600;--w-value:500;--radius:4px;--touch:44px}
:root[data-theme=light]{--bg-0:#F4F4F1;--bg-1:#FFFFFF;--bg-2:#EBEBE6;--bg-3:#E0E0DA;--line:#1A1A1A;--line-soft:#BDBDB6;--rule:2px;
--text:#0A0A0A;--text-dim:#3D3D3D;--accent:#00469E;--on-accent:#FFFFFF;--accent-soft:#D6E6FA;
--ok:#17703D;--ok-fg:#0F5132;--ok-bg:#D3F2DF;--warn:#C88400;--warn-fg:#5C3700;--warn-bg:#FFE8B3;
--bad:#B00000;--bad-fg:#7A0000;--bad-bg:#FFD6D6;--on-bad:#FFFFFF;--on-warn:#0A0A0A;
--sky:#2F6DB0;--earth:#7A5530;--horizon:#FFFFFF;--grid-fine:#D2D2CC;--grid-major:#9A9A94;
--c-1:#0A0A0A;--c-2:#2457A6;--c-3:#7A5A1E;--c-4:#5B3FA0;--w-label:700;--w-value:600}
"""

CSS = TOKENS + """
*{box-sizing:border-box}
html,body{margin:0;height:100%;background:var(--bg-0);color:var(--text);font:var(--fs-2)/1.35 var(--font);font-variant-numeric:tabular-nums}
button,input,select{font:inherit;color:inherit}
#app{display:grid;height:100vh;grid-template-columns:minmax(0,1fr);grid-template-rows:52px 76px minmax(0,1fr) 32px}
#titlebar{display:flex;white-space:nowrap;overflow:hidden;min-width:0;align-items:stretch;background:var(--bg-2);border-bottom:var(--rule) solid var(--line);padding-left:10px}
.brand{display:flex;align-items:center;gap:7px;color:var(--text-dim);margin-right:14px}.brand b{color:var(--text);font-weight:600}
.tab{background:none;border:0;border-bottom:2px solid transparent;padding:0 14px;color:var(--text-dim);letter-spacing:.06em;font-size:var(--fs-1)}
.tab.active{color:var(--text);border-bottom-color:var(--text);font-weight:var(--w-label)}
.linkstrip{display:flex;align-items:center;gap:6px;margin-left:16px;padding-left:14px;border-left:var(--rule) solid var(--line)}
.lamp{font-size:var(--fs-1);letter-spacing:.06em;padding:1px 6px;border:var(--rule) solid var(--text-dim);border-radius:var(--radius)}
.lamp.ok{border-color:var(--ok);color:var(--text)}.lamp.warn{border-color:var(--warn);background:var(--warn-bg);color:var(--warn-fg)}
.lamp.bad{border-color:var(--bad);background:var(--bad-bg);color:var(--bad-fg)}.lamp.none{border-style:dashed;color:var(--text-dim)}
.linkdot{width:9px;height:9px;border-radius:50%;background:var(--ok);display:inline-block}
.title-right{margin-left:auto;display:flex;align-items:center;gap:8px;padding-right:10px}
.badge{font-size:var(--fs-1);padding:1px 6px;border:var(--rule) solid var(--line);border-radius:var(--radius);color:var(--text-dim)}
.btn{min-height:36px;padding:0 12px;font-weight:var(--w-label);background:var(--bg-2);border:var(--rule) solid var(--line);border-radius:var(--radius);cursor:pointer}
.btn.primary{background:var(--accent);color:var(--on-accent);border-color:var(--accent)}
.btn:disabled{color:var(--text-dim);background:var(--bg-1);border-style:dashed;cursor:default}
.btn.stop{background:var(--bad-bg);border:2px solid var(--bad);color:var(--bad-fg);min-height:60px;min-width:160px;font-size:var(--fs-3);letter-spacing:.06em}
#ribbon{display:flex;background:var(--bg-2);border-bottom:var(--rule) solid var(--line);padding:4px 6px 0}
.rgroup{display:flex;flex-direction:column;border-right:var(--rule) solid var(--line);padding:0 10px}
.rbtns{display:flex;align-items:center;gap:4px;flex:1}
.rbtn{min-width:64px;height:40px;background:none;border:1px solid transparent;border-radius:var(--radius);font-size:var(--fs-1)}
.rlabel{text-align:center;font-size:var(--fs-1);letter-spacing:.08em;color:var(--text-dim);padding:0 0 3px}
#main{display:grid;grid-template-columns:230px minmax(0,1fr);min-height:0}
#vnav{background:var(--bg-1);border-right:var(--rule) solid var(--line);overflow:auto;padding:6px 0}
#vnav h4{margin:10px 12px 4px;font-size:var(--fs-1);letter-spacing:.1em;color:var(--text-dim);font-weight:var(--w-label)}
#vnav a{display:flex;justify-content:space-between;padding:7px 12px;color:var(--text);text-decoration:none;border-left:3px solid transparent}
#vnav a.sel{background:var(--accent-soft);border-left-color:var(--accent);font-weight:var(--w-label)}
#vnav a.later{color:var(--text-dim)}
.mk{font-size:var(--fs-1);color:var(--text-dim)}.mk.done{color:var(--ok-fg)}.mk.att{color:var(--warn-fg)}
#page{overflow:auto;min-width:0}
.phead{display:flex;align-items:baseline;gap:12px;padding:12px 16px 4px}
.phead h1{margin:0;font-size:var(--fs-4);font-weight:var(--w-label)}.phead p{margin:0;color:var(--text-dim)}
.chip{font-size:var(--fs-1);letter-spacing:.06em;padding:0 5px;border-radius:var(--radius);border:var(--rule) solid var(--line);color:var(--text-dim)}
.chip.live{color:var(--text);border-color:var(--text-dim)}.chip.gap{color:var(--warn-fg);border-color:var(--warn);border-style:dashed}
.chip.ok{color:var(--ok-fg);border-color:var(--ok)}
.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(320px,1fr));gap:8px;padding:8px 16px 16px;align-items:start}
.card{background:var(--bg-1);border:var(--rule) solid var(--line);border-radius:var(--radius);min-width:0}
.card.span2{grid-column:span 2}.card.full{grid-column:1/-1}
.card>header{display:flex;align-items:center;gap:8px;padding:8px 12px;border-bottom:var(--rule) solid var(--line-soft);font-size:var(--fs-1);letter-spacing:.08em;font-weight:var(--w-label)}
.card>header .chip{margin-left:auto;font-weight:normal}
.cb{padding:10px 12px}
.row{display:flex;align-items:center;gap:10px;padding:5px 0;border-bottom:1px solid var(--line-soft)}.row:last-child{border-bottom:0}
.row>span:first-child{color:var(--text-dim);min-width:150px}
.val{font-size:var(--fs-4);font-weight:var(--w-value);font-family:var(--mono)}
.mono{font-family:var(--mono)}.dim{color:var(--text-dim)}.note{font-size:var(--fs-1);color:var(--text-dim)}
.ok{color:var(--ok-fg)}.bad{color:var(--bad-fg)}.warn{color:var(--warn-fg)}
.cardbar{display:flex;gap:8px;align-items:center;padding:8px 12px;border-top:var(--rule) solid var(--line-soft)}
.caution{border:2px solid var(--warn);background:var(--warn-bg);color:var(--warn-fg);padding:10px 12px;border-radius:var(--radius);font-weight:var(--w-label)}
.warning{border:2px solid var(--bad);background:var(--bad-bg);color:var(--bad-fg);padding:10px 12px;border-radius:var(--radius);font-weight:var(--w-label)}
#statusbar{display:flex;align-items:center;gap:16px;padding:0 12px;background:var(--bg-2);border-top:var(--rule) solid var(--line);font-size:var(--fs-1)}
#statusbar b{font-weight:600}
.bar{position:relative;height:22px;background:var(--bg-2);border:var(--rule) solid var(--line);border-radius:var(--radius);flex:1}
.bar i{position:absolute;left:0;top:0;bottom:0;background:var(--accent-soft);border-right:3px solid var(--accent)}
.tick{position:absolute;top:-2px;bottom:-2px;border-left:1px dashed var(--text-dim)}
table{border-collapse:collapse;width:100%}td,th{text-align:left;padding:5px 8px;border-bottom:1px solid var(--line-soft)}
th{font-size:var(--fs-1);color:var(--text-dim);font-weight:var(--w-label);letter-spacing:.06em}
.radio{display:flex;gap:10px;padding:6px 0;border-bottom:1px solid var(--line-soft)}.radio:last-child{border:0}
.radio input{width:20px;height:20px;margin-top:2px}.radio b{display:block}
.mockflag{position:fixed;right:10px;bottom:40px;font-size:var(--fs-1);color:var(--text-dim);background:var(--bg-2);border:1px dashed var(--line);padding:2px 8px;border-radius:var(--radius)}
"""

TABS = ["SETUP", "PLAN", "FLY", "ANALYZE", "SETTINGS"]

NAV = [
    ("START", [("Overview", "overview", "done"), ("Setup flow", "setup-flow", "att")]),
    ("HARDWARE", [("Firmware", "firmware", ""), ("Actuators", "actuators", "att"), ("Sensors and calibration", "sensors", "done"),
                  ("Serial ports", None, "done"), ("Battery", None, "later")]),
    ("CONTROL", [("Radio", "radio", "done"), ("Flight modes", None, "done"), ("Safety", "safety", "att")]),
    ("TUNE", [("Frame presets", "presets", ""), ("Tuning", None, "")]),
    ("VIDEO", [("VTX", None, ""), ("OSD layout", "osd-layout", "")]),
    ("ADVANCED", [("Parameters", None, ""), ("Terminal", "terminal", "")]),
]
MARK = {"done": '<span class="mk done">&#10003;</span>', "att": '<span class="mk att">! check</span>',
        "later": '<span class="mk">(later)</span>', "": ""}


def nav(sel):
    out = []
    for group, items in NAV:
        out.append(f"<h4>{group}</h4>")
        for name, href, mk in items:
            cls = "sel" if href == sel else ("later" if mk == "later" else "")
            link = f"{href}.html" if href else "#"
            out.append(f'<a class="{cls}" href="{link}">{name}{MARK[mk]}</a>')
    return "".join(out)


def shell(sel, title, purpose, chip, body, rc="ok"):
    tabs = "".join(f'<button class="tab{" active" if t == "SETUP" else ""}">{t}</button>' for t in TABS)
    lamps = (f'<span class="lamp ok">GYRO &#10003;</span><span class="lamp ok">ACC &#10003;</span>'
             f'<span class="lamp none">MAG &#8211;</span><span class="lamp ok">BARO &#10003;</span>'
             f'<span class="lamp none">GNSS &#8211;</span><span class="lamp {rc}">RC {"&#10003;" if rc == "ok" else "&#10007;"}</span>'
             f'<span class="lamp warn">BATT !</span>')
    return f"""<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!doctype html><html lang="en" data-theme="dark"><head><meta charset="utf-8">
<title>OxiDeck mockup: {title}</title><style>{CSS}</style></head><body>
<div id="app">
<header id="titlebar"><div class="brand"><b>OxiDeck</b><span class="badge">MOCKUP</span></div>
<nav style="display:flex">{tabs}</nav>
<div class="linkstrip"><span class="linkdot"></span><span class="mono">COM5</span>
<button class="btn">Disconnect</button>{lamps}<span class="lamp ok">DISARMED</span></div>
<div class="title-right"><span class="badge">No alerts</span>
<button class="btn" onclick="var r=document.documentElement;r.dataset.theme=r.dataset.theme==='light'?'dark':'light'">Theme</button></div></header>
<section id="ribbon">
<div class="rgroup"><div class="rbtns"><button class="rbtn">Save</button><button class="rbtn">Reload</button></div><div class="rlabel">PARAMETERS</div></div>
<div class="rgroup"><div class="rbtns"><button class="rbtn">Restart board</button></div><div class="rlabel">BOARD</div></div>
<div class="rgroup"><div class="rbtns"><button class="rbtn">Continue (4 of 8)</button></div><div class="rlabel">SETUP FLOW</div></div>
</section>
<div id="main"><nav id="vnav">{nav(sel)}</nav>
<div id="page"><div class="phead"><h1>{title}</h1><p>{purpose}</p>{chip}</div>{body}</div></div>
<footer id="statusbar"><span><span class="linkdot"></span> USB COM5</span><span>Mode: <b>Stabilize</b></span><span><b>DISARMED</b></span>
<span>Battery: <b>15.9 V</b> (3.97 V/cell)</span><span>Params: <b>184/184</b></span><span style="flex:1"></span><span class="dim">57 Hz</span></footer>
</div><div class="mockflag">Static mockup &middot; values are examples</div></body></html>"""


def chbars():
    names = ["Roll", "Pitch", "Throttle", "Yaw", "ARM", "MODE", "RETURN", "KILL"] + [f"AUX {i}" for i in range(9, 17)]
    vals = [1512, 1488, 1032, 1500, 1000, 1500, 1000, 1000, 1500, 1500, 1000, 2000, 1500, 1500, 1500, 1500]
    rows = []
    for i, (n, v) in enumerate(zip(names, vals), 1):
        pct = (v - 1000) / 10
        pos = "low" if v < 1300 else ("high" if v >= 1700 else "mid")
        if i in (1, 2, 4) or n.startswith("Throttle"):
            pos = ""
        rows.append(f'<div class="row"><span style="min-width:120px"><b class="mono">CH{i:<2}</b> {n}</span>'
                    f'<div class="bar"><i style="width:{pct:.0f}%"></i><span class="tick" style="left:30%"></span>'
                    f'<span class="tick" style="left:50%"></span><span class="tick" style="left:70%"></span></div>'
                    f'<span class="mono" style="min-width:64px;text-align:right">{v} &micro;s</span>'
                    f'<span class="note" style="min-width:36px">{pos}</span></div>')
    return "".join(rows)


def gimbal(x, y, label):
    return (f'<div style="text-align:center"><svg width="150" height="150" viewBox="0 0 150 150">'
            f'<rect x="1" y="1" width="148" height="148" rx="6" fill="none" stroke="var(--line)" stroke-width="2"/>'
            f'<path d="M75 8V142M8 75H142" stroke="var(--grid-major)"/>'
            f'<circle cx="{x}" cy="{y}" r="9" fill="var(--accent)"/></svg><div class="note">{label}</div></div>')


def quad3d():
    # A static oblique drawing of a quad X with the horizon behind it.
    return """<svg viewBox="0 0 520 300" width="100%" style="max-height:300px;display:block;background:linear-gradient(var(--sky) 0 46%,var(--horizon) 46% 46.6%,var(--earth) 46.6%)">
<g transform="translate(260 150) rotate(-12) skewX(-8)">
<g stroke="var(--text)" stroke-width="8" stroke-linecap="round"><path d="M-120 -50L120 50M-120 50L120 -50"/></g>
<rect x="-34" y="-22" width="68" height="44" rx="6" fill="var(--bg-2)" stroke="var(--text)" stroke-width="3"/>
<path d="M18 -10L40 0L18 10Z" fill="var(--accent)"/>
<g fill="none" stroke="var(--accent)" stroke-width="3"><ellipse cx="-120" cy="-50" rx="46" ry="14"/><ellipse cx="120" cy="50" rx="46" ry="14"/></g>
<g fill="none" stroke="var(--c-3)" stroke-width="3"><ellipse cx="120" cy="-50" rx="46" ry="14"/><ellipse cx="-120" cy="50" rx="46" ry="14"/></g>
<g font-size="16" fill="var(--text)" font-family="Segoe UI"><text x="-128" y="-70">M4 &#8635;</text><text x="104" y="-70">M2 &#8634;</text><text x="104" y="86">M1 &#8635;</text><text x="-136" y="86">M3 &#8634;</text></g>
</g><text x="12" y="24" font-size="14" fill="var(--text)" font-family="Segoe UI">FRONT &#8594;</text></svg>"""


def graph(color, seed, label, unit):
    import math
    pts = " ".join(f"{x*6},{60 - 40*math.sin(x/5+seed)*math.cos(x/13+seed*2):.1f}" for x in range(0, 101))
    return (f'<div style="margin-bottom:8px"><div class="note">{label} <span class="mono">({unit})</span></div>'
            f'<svg viewBox="0 0 600 120" width="100%" height="110" style="background:var(--bg-0);border:1px solid var(--line)">'
            f'<path d="M0 60H600" stroke="var(--grid-major)"/><path d="M0 20H600M0 100H600" stroke="var(--grid-fine)"/>'
            f'<polyline points="{pts}" fill="none" stroke="{color}" stroke-width="2"/></svg></div>')


def nodata(label, gap):
    return (f'<div style="margin-bottom:8px"><div class="note">{label}</div><div style="height:90px;display:flex;align-items:center;'
            f'justify-content:center;border:1px dashed var(--line);color:var(--text-dim)">Not sent by this firmware '
            f'<span class="chip gap" style="margin-left:8px">GAP {gap}</span></div></div>')


PAGES = {}

PAGES["overview"] = ("Overview", "The vehicle at a glance; what still blocks arming.", '<span class="chip live">LIVE</span>', f"""
<div class="cards">
<section class="card span2"><header>ATTITUDE<span class="chip live">ATTITUDE 25 Hz</span></header>{quad3d()}
<div class="cardbar"><span>Roll <span class="val">4.2&deg;</span></span><span>Pitch <span class="val">-2.0&deg;</span></span>
<span>Yaw <span class="val">087&deg;</span></span><span style="flex:1"></span><button class="btn">Zero yaw (view only)</button></div></section>
<section class="card"><header>SETUP FLOW</header><div class="cb">
<div class="row"><span>Done</span><span class="val">4 of 8</span></div>
<div class="row"><span>Next step</span><b>5 Flight modes</b></div>
<div class="row"><span>Skipped</span><span class="warn">! 3 Motor order and direction</span></div></div>
<div class="cardbar"><button class="btn primary">Continue</button></div></section>
<section class="card"><header>SENSORS<span class="chip live">SYS_STATUS</span></header><div class="cb">
<div class="row"><span>Gyro</span><b class="ok">&#10003; healthy</b></div><div class="row"><span>Accelerometer</span><b class="ok">&#10003; healthy</b></div>
<div class="row"><span>Compass</span><span class="dim">&#8211; not fitted</span></div><div class="row"><span>Barometer</span><b class="ok">&#10003; healthy</b></div>
<div class="row"><span>GNSS</span><span class="dim">&#8211; no GPS port</span></div><div class="row"><span>Receiver</span><b class="ok">&#10003; frames, LQ 100 %</b></div>
<div class="row"><span>Battery</span><b class="warn">! 3.97 V/cell, near BAT_WARN_V</b></div></div></section>
<section class="card"><header>PRE-FLIGHT CHECKLIST</header><div class="cb">
<div class="warning" style="margin-bottom:8px">&#10007; NOT READY &middot; 2 items</div>
<div class="row"><span>Accelerometer</span><b class="bad">&#10007; not calibrated</b></div>
<div class="row"><span>Motor order</span><b class="warn">! not confirmed</b></div>
<div class="row"><span>RC link</span><b class="ok">&#10003; ready</b></div></div><div class="cardbar"><button class="btn">Open full checklist</button></div></section>
<section class="card"><header>BOARD AND FIRMWARE</header><div class="cb">
<div class="row"><span>Board image</span><b class="mono">geprc-f405-hd</b></div>
<div class="row"><span>Runs from</span><b>L1 slot A (OxiBoot)</b></div>
<div class="row"><span>Firmware stamp</span><b class="mono ok">crc ok</b></div>
<div class="row"><span>Version, UID</span><span class="dim">awaiting</span><span class="chip gap">GAP F-2</span></div></div></section>
</div>""")

PAGES["setup-flow"] = ("Setup flow", "Step by step, from the board to the failsafe. Disarmed only.", "", """
<div style="display:flex;gap:4px;padding:4px 16px 8px;flex-wrap:wrap">""" + "".join(
    f'<span class="chip {c}" style="padding:4px 10px;font-size:var(--fs-1)">{m} {i} {n}</span>' for i, (n, c, m) in enumerate([
        ("Board", "ok", "&#10003;"), ("Frame", "ok", "&#10003;"), ("Motor order and direction", "live", "&#9654;"),
        ("Radio", "ok", "&#10003;"), ("Flight modes", "", ""), ("Calibrations", "", ""), ("Failsafe", "", ""), ("Review", "", "")], 1)) + f"""</div>
<div class="cards"><section class="card span2"><header>STEP 3 OF 8 &middot; MOTOR ORDER AND DIRECTION<span class="chip live">DO_MOTOR_TEST</span></header><div class="cb">
<div class="warning" style="margin-bottom:10px">PROPELLERS OFF &middot; acknowledged this session</div>
<p>Hold <b>Spin next motor</b>. One motor turns at 8 %. Then answer both questions.</p>
<div style="display:flex;gap:16px;align-items:flex-start;flex-wrap:wrap">
<svg viewBox="0 0 260 220" width="260" height="220"><path d="M50 40L210 180M210 40L50 180" stroke="var(--text)" stroke-width="7"/>
<rect x="105" y="90" width="50" height="40" rx="4" fill="var(--bg-2)" stroke="var(--text)" stroke-width="2"/>
<g fill="var(--bg-1)" stroke="var(--text-dim)" stroke-width="2"><circle cx="50" cy="40" r="30"/><circle cx="50" cy="180" r="30"/><circle cx="210" cy="180" r="30"/></g>
<circle cx="210" cy="40" r="30" fill="var(--bg-1)" stroke="var(--accent)" stroke-width="4"/>
<g font-size="15" fill="var(--text)" text-anchor="middle" font-family="Segoe UI"><text x="50" y="45">?</text><text x="50" y="185">?</text><text x="210" y="185">M1 &#10003;</text><text x="210" y="45">M2 ?</text></g>
<text x="130" y="16" text-anchor="middle" font-size="14" fill="var(--text-dim)" font-family="Segoe UI">FRONT &#8593;</text></svg>
<div style="flex:1;min-width:260px"><div class="row"><span>Output under test</span><b class="mono">OUT2</b></div>
<div class="row"><span>1. Which position spun?</span><b>front right (clicked)</b></div>
<div class="row"><span>2. Which way?</span><button class="btn">As drawn &#8634;</button><button class="btn">Opposite</button></div>
<div class="row"><span>Staged</span><span class="mono">OUT2_FUNC = Motor 2 &middot; changed</span></div>
<div style="margin-top:12px"><button class="btn primary" style="min-height:60px;min-width:220px">HOLD: Spin next motor</button></div>
<p class="note">Release stops it at once. Esc or Space also stops.</p></div></div></div>
<div class="cardbar"><button class="btn">Back</button><button class="btn">Skip step</button><span style="flex:1"></span>
<span class="note">Next needs 2 more motors answered</span><button class="btn" disabled>Next</button></div></section></div>""")

PAGES["radio"] = ("Radio", "What the receiver sends, live; which stick is which.", '<span class="chip live">RC_CHANNELS 8 Hz</span>', f"""
<div class="cards"><section class="card span2"><header>CHANNELS<span class="chip live">16 of 16 &middot; LQ 100 %</span></header>
<div class="cb">{chbars()}<p class="note">Marks at 1300 and 1700 &micro;s are the switch thresholds (low / mid / high).</p></div></section>
<section class="card"><header>STICKS</header><div class="cb" style="display:flex;gap:16px;justify-content:center">
{gimbal(75, 140, "Yaw / Throttle (left)")}{gimbal(80, 72, "Roll / Pitch (right)")}</div>
<div class="cb"><div class="row"><span>Receiver</span><b>CRSF / ExpressLRS on SER2</b></div>
<div class="row"><span>Failsafe flag</span><span class="dim">not reported</span><span class="chip gap">GAP F-9</span></div></div></section>
<section class="card"><header>STICK MAPPING</header><div class="cb">
<div class="row"><span>Roll</span><b class="mono">CH1</b><button class="btn">Detect</button></div>
<div class="row"><span>Pitch</span><b class="mono">CH2</b><button class="btn">Detect</button></div>
<div class="row"><span>Throttle</span><b class="mono">CH3</b><button class="btn">Detect</button></div>
<div class="row"><span>Yaw</span><b class="mono">CH4</b><button class="btn">Detect</button></div></div>
<div class="cardbar"><button class="btn" disabled>Save (0)</button><button class="btn" disabled>Revert</button><span class="note">nothing changed</span></div></section></div>""")


def motorcol(n, pct, held=False):
    h = 140
    fill = int(h * pct / 15)
    btn = ('<button class="btn primary" style="min-height:60px;width:120px;outline:3px solid var(--accent);outline-offset:2px">RUNNING M%d</button>' % n
           if held else f'<button class="btn" style="min-height:60px;width:120px">HOLD TO RUN M{n}</button>')
    return (f'<div style="display:flex;flex-direction:column;align-items:center;gap:6px;padding:8px;border:1px solid var(--line-soft);border-radius:var(--radius)">'
            f'<b>M{n}</b><span class="val">{pct} %</span>'
            f'<div style="display:flex;gap:10px;align-items:flex-end;height:{h}px">'
            f'<div style="width:14px;height:{h}px;background:var(--bg-2);border:1px solid var(--line);position:relative">'
            f'<div style="position:absolute;bottom:{fill-8}px;left:-9px;width:30px;height:14px;background:var(--text);border-radius:3px"></div></div>'
            f'<div style="width:16px;height:{h}px;background:var(--bg-0);border:1px solid var(--line);position:relative">'
            f'<div style="position:absolute;bottom:0;left:0;right:0;height:{fill if held else 0}px;background:var(--ok)"></div></div></div>'
            f'<span class="note mono">{1000 + (pct*10 if held else 0)} &micro;s{" &middot; 2140 rpm" if held else ""}</span>{btn}'
            f'<span class="note">{"direction: as drawn?" if held else "&nbsp;"}</span></div>')


PAGES["sensors"] = ("Sensors and calibration", "Live readings and the calibrations, in the order they are done.", '<span class="chip live">LIVE</span>', f"""
<div class="cards"><section class="card span2"><header>LIVE READINGS<span class="chip">10 s window</span></header><div class="cb">
{graph("var(--c-2)", 0.3, "Gyro roll rate", "deg/s")}{graph("var(--c-3)", 1.4, "Gyro pitch rate", "deg/s")}
{nodata("Accelerometer x, y, z (m/s&sup2;)", "F-1")}{nodata("Barometer altitude (m)", "F-1")}</div>
<div class="cardbar"><button class="btn">Pause</button><span class="note">Autoscale off; scale 100 deg/s</span></div></section>
<section class="card"><header>GYRO</header><div class="cb"><p>Keep the vehicle still.</p><button class="btn primary">Calibrate gyro</button>
<p class="note ok">&#10003; Last: done, bias 0.3 deg/s</p></div></section>
<section class="card"><header>ACCELEROMETER &middot; 6 SIDES</header><div class="cb">
<div style="display:grid;grid-template-columns:repeat(3,1fr);gap:6px">""" + "".join(
    f'<div class="chip {"ok" if d else ""}" style="padding:8px;text-align:center">{"&#10003; " if d else ""}{s}</div>'
    for s, d in [("Level", 1), ("Upside down", 1), ("Nose up", 1), ("Nose down", 0), ("Left", 0), ("Right", 0)]) + """</div>
<p>3 of 6. Now: <b>nose down</b>, hold still.</p><button class="btn primary">Start calibration</button></div></section>
<section class="card"><header>COMPASS</header><div class="cb"><p class="dim">&#8211; No compass on this board image.</p></div></section></div>""")

PAGES["firmware"] = ("Firmware", "Load a firmware file and flash it. The board is found by itself.", "", """
<div class="cards"><section class="card full"><header>BOARD</header><div class="cb">
<div class="row"><span>Connected board</span><b>Oxipilot firmware, running</b><span class="chip ok">&#10003; firmware check OK</span></div>
<div class="row"><span>Board name</span><span class="dim">read from its bootloader when you flash</span></div></div></section>
<section class="card full"><header>1 &middot; LOAD FIRMWARE</header><div class="cb">
<button class="btn primary" style="min-height:48px">Load firmware file&hellip;</button>
<span class="mono" style="margin-left:10px">oxipilot-0.9.2-geprc-f405-hd.img</span>
<div class="row" style="margin-top:10px"><span>Firmware</span><b>Oxipilot 0.9.2 for STM32F405 boards &middot; 412 KB</b><span class="chip ok">&#10003; file OK</span></div>
<details style="margin-top:6px"><summary class="note">Details</summary><div class="note mono" style="padding:6px 0">layout 0x570b8902 &middot; min bootloader 0.1.0 &middot; CRC-32 5a1e09c3 &#10003; &middot; SHA-256 9f3c&hellip; &#10003;</div></details></div></section>
<section class="card full"><header>2 &middot; FLASH</header><div class="cb">
<div style="display:flex;gap:16px;align-items:center;flex-wrap:wrap"><button class="btn primary" style="min-height:60px;min-width:240px;font-size:18px">Flash firmware</button>
<span class="note">Keeps your settings. Do not unplug until it says Done.</span></div>
<div style="margin-top:16px"><div class="row" style="border:0"><span>Writing the firmware&hellip;</span><b class="mono">63 % &middot; about 9 s left</b></div>
<div class="bar" style="height:26px"><i style="width:63%"></i></div>
<div class="note" style="margin-top:6px">&#10003; Restart board &nbsp;&#10003; Find bootloader &nbsp;&#10003; Check file fits board &nbsp;<b>&#9679; Write</b> &nbsp;&ndash; Start new firmware</div></div>
<div class="row" style="margin-top:10px"><span>Example error</span><span class="bad">&#10007; This file is for a different board (STM32H743). Nothing was changed. Load the file made for your board.</span></div></div></section>
<section class="card full"><header>&#9656; RECOVERY: BOARD WON'T START OR WON'T CONNECT?</header><div class="cb">
<p class="note">Collapsed by default. Opened:</p>
<div class="row"><span>1. Flash again</span><span>After a failed write the bootloader waits on USB: press <b>Flash firmware</b>, it is found by itself.</span></div>
<div class="row"><span>2. Unplug and plug in</span><span>If nothing is found: unplug USB, plug it in again, press Flash.</span></div>
<div class="row"><span>3. Chip's built-in loader</span><span>Last resort, guided: restart into it (or hold BOOT while plugging in), then reinstall the bootloader. <span class="chip gap">later in OxiDeck</span></span></div>
<details><summary class="note">For developers: board image, bootloader update, Cube Orange (.apj)</summary><div class="note">Kept out of the main flow.</div></details></div></section></div>""")



def motor_rows():
    rows = ""
    for out, (m, pos, spin, rev) in enumerate([(1, "Front right", "CCW", False), (2, "Rear left", "CCW", False), (3, "Front left", "CW", False), (4, "Rear right", "CW", True)], 1):
        rows += (f'<div class="row"><span style="min-width:80px"><b>OUT{out}</b> <span class="note">PA{7+out}</span></span>'
                 f'<select class="btn"><option>Motor {m}</option></select><span class="note" style="flex:1">{pos} &middot; {spin}</span></div>')
    return rows


def test_cols():
    h = ""
    for m, dirn in [(1, "Normal"), (2, "Normal"), (3, "Normal"), (4, "Reversed")]:
        held = m == 2
        h += (f'<div style="display:flex;flex-direction:column;align-items:center;gap:6px;width:150px;padding:8px;border:1px solid var(--line);border-radius:4px">'
              f'<b>Motor {m}</b><span class="val">{10 if held else 6} %</span>'
              f'<input type="range" min="1" max="15" value="{10 if held else 6}" style="width:120px">'
              f'<button class="btn{" primary" if held else ""}" style="min-height:52px;width:130px">{"RUNNING" if held else "HOLD TO SPIN"}</button>'
              f'<label class="note">Spin: <select class="btn"><option>{dirn}</option><option>{"Reversed" if dirn == "Normal" else "Normal"}</option></select></label></div>')
    return h


PAGES["actuators"] = ("Actuators", "Frame, which output drives which motor, and testing, on one page.", '<span class="chip live">OUTn_FUNC / OUT_TIMn / MOT_REV / MOT_IDLE</span>', f"""
<div class="cards"><section class="card full"><header>GEOMETRY</header><div class="cb" style="display:flex;gap:20px;align-items:flex-start;flex-wrap:wrap">
<div><div class="row"><span>Frame</span><select class="btn"><option>Quadrotor X</option></select></div>
<svg viewBox="0 0 260 230" width="260" height="230"><path d="M50 50L210 190M210 50L50 190" stroke="var(--text)" stroke-width="7"/><rect x="105" y="95" width="50" height="40" rx="4" fill="var(--bg-2)" stroke="var(--text)" stroke-width="2"/>
<path d="M130 80l-10 12h20z" fill="var(--accent)"/>
<g fill="var(--bg-1)" stroke="var(--text-dim)" stroke-width="2"><circle cx="50" cy="50" r="30"/><circle cx="210" cy="50" r="30"/><circle cx="50" cy="190" r="30"/><circle cx="210" cy="190" r="30"/></g>
<g font-size="15" fill="var(--text)" text-anchor="middle" font-family="Segoe UI"><text x="210" y="47">1</text><text x="210" y="64" font-size="11">CCW &#8634;</text><text x="50" y="187">2</text><text x="50" y="204" font-size="11">CCW &#8634;</text><text x="50" y="47">3</text><text x="50" y="64" font-size="11">CW &#8635;</text><text x="210" y="187">4</text><text x="210" y="204" font-size="11">CW &#8635;</text></g>
<text x="130" y="16" text-anchor="middle" font-size="13" fill="var(--text-dim)" font-family="Segoe UI">FRONT</text></svg></div>
<div style="flex:1;min-width:260px"><button class="btn primary" style="min-height:52px">Identify &amp; assign motors&hellip;</button>
<p class="note">Props off. Hold to spin each output in turn, then click the motor that turned on the picture. The outputs are assigned for you.</p></div></div></section>
<section class="card full"><header>ACTUATOR OUTPUTS</header><div class="cb">
<div style="display:flex;gap:4px;margin-bottom:8px"><span class="chip live" style="padding:4px 12px">Group 1 &middot; OUT1&ndash;3</span><span class="chip" style="padding:4px 12px">Group 2 &middot; OUT4</span></div>
<div class="row"><span>Protocol (group 1)</span><select class="btn"><option>DShot600</option></select><span class="note">all outputs of a group share it</span></div>
{motor_rows()}
<details><summary class="note">Advanced: disarmed / min / max values</summary><div class="note">Not in this firmware yet (see the list at the bottom).</div></details></div></section>
<section class="card full"><header>ACTUATOR TESTING</header><div class="cb">
<label class="warning" style="display:flex;gap:10px;align-items:center"><input type="checkbox" checked style="width:24px;height:24px"> PROPELLERS ARE OFF &middot; enable testing</label>
<div style="display:flex;gap:10px;flex-wrap:wrap;margin:10px 0">{test_cols()}</div>
<div class="row"><span>Motor idle</span><b class="mono">5.5 %</b><button class="btn">HOLD: spin a motor at idle</button><span class="note">too low: a motor can stop in a fast descent; too high: it won't come down</span></div>
<div style="margin-top:8px"><button class="btn stop">STOP ALL</button> <span class="note">Release stops a motor. Disabled while armed.</span></div></div></section>
<section class="card full"><header>NOT IN THIS FIRMWARE YET</header><div class="cb note">
<div class="row"><span>Spin all motors together</span><span class="chip gap">GAP F-5</span></div>
<div class="row"><span>Servo functions, min / max / disarmed</span><span class="chip gap">GAP F-14</span></div>
<div class="row"><span>Servo test slider</span><span class="chip gap">GAP F-15</span></div>
<div class="row"><span>Dynamic idle</span><span class="chip gap">GAP F-17</span></div></div></section>
<section class="card full"><div class="cardbar"><button class="btn primary">Save and reboot (2)</button><button class="btn">Revert</button><span class="note">OUT2: Motor 1 &rarr; Motor 2 &middot; Motor 4 spin: reversed</span></div></section></div>""")

PAGES["terminal"] = ("Terminal", "Typed commands over MAVLink: read, set, dump and restore parameters.", '<span class="chip">LOCAL COMMANDS</span>', """
<div class="cards"><section class="card span2"><header>TERMINAL</header>
<pre class="mono" style="margin:0;padding:12px;min-height:360px;background:var(--bg-0);font-size:var(--fs-2);white-space:pre-wrap">oxideck&gt; get RATE_RP_*
RATE_RP_P = 0.150   (0.01 .. 0.6, default 0.150)
RATE_RP_I = 0.200   (0 .. 1, default 0.200)
RATE_RP_D = 0.003   (0 .. 0.03, default 0.003)
oxideck&gt; set RATE_RP_P 0.075
sent, waiting &hellip; <span class="ok">&#10003; confirmed by the vehicle: RATE_RP_P = 0.075 (not stored; type save)</span>
oxideck&gt; sett AIRMODE 1
<span class="bad">&#10007; unknown command 'sett'; did you mean 'set'?</span>
oxideck&gt; diff
# OxiDeck diff &middot; board geprc-f405-hd &middot; firmware crc 5a1e09c3
RATE_RP_P 0.075
THR_HOVER 0.4
RC_PROTO 1
oxideck&gt; restore 5inch-backup.txt
<span class="warn">3 changes; review them in the table and press Apply (3)</span>
oxideck&gt; <span style="background:var(--text);color:var(--bg-0)"> </span></pre>
<div class="cardbar"><span class="note">help &middot; status &middot; get &middot; set &middot; diff &middot; dump [all|changed] &middot; restore &middot; save &middot; reboot</span><span style="flex:1"></span><button class="btn">Dump to file&hellip;</button><button class="btn">Restore from file&hellip;</button></div></section>
<section class="card"><header>RESTORE &middot; 5inch-backup.txt</header><div class="cb"><table>
<tr><th>Parameter</th><th>Vehicle</th><th>File</th><th>Check</th></tr>
<tr><td class="mono">RATE_RP_I</td><td class="mono">0.200</td><td class="mono">0.100</td><td class="ok">&#10003; in range</td></tr>
<tr><td class="mono">RATE_Y_P</td><td class="mono">0.200</td><td class="mono">0.100</td><td class="ok">&#10003; in range</td></tr>
<tr><td class="mono">GYRO_LPF_HZ</td><td class="mono">40</td><td class="mono">900</td><td class="bad">&#10007; over 400</td></tr></table>
<p class="note">Lines naming parameters this vehicle does not have are listed and skipped.</p></div>
<div class="cardbar"><button class="btn" disabled>Apply (3)</button><span class="note">1 value out of range: fix the file or untick it</span></div></section></div>""")

PAGES["presets"] = ("Frame presets", "Starting values by frame size. Shows every change before it is applied.", "", """
<div class="cards">""" + "".join(f"""<section class="card"><header>{n}<span class="chip {c}">{s}</span></header><div class="cb">
<p class="note">{d}</p><button class="btn{' primary' if sel else ''}"{'' if ok else ' disabled'}>{'Show changes' if ok else 'No values yet'}</button></div></section>""" for n, c, s, d, ok, sel in [
    ("NANO 65&ndash;100 MM, BRUSHED", "ok", "FLOWN", "Crazyflie 2.1 class, 30 g. Source: Oxipilot book, first-flight tuning.", 1, 0),
    ("3-INCH", "gap", "NOT YET", "No values published by Oxipilot yet (gap F-7).", 0, 0),
    ("5-INCH FREESTYLE", "", "SIMULATED", "Simulated 5-inch plant. Not flight-tested.", 1, 1),
    ("7-INCH LONG RANGE", "gap", "NOT YET", "No values published by Oxipilot yet (gap F-7).", 0, 0),
    ("10-INCH, 2 KG CLASS", "", "DEFAULTS", "The vehicle's own defaults (PX4 base values).", 1, 0)]) + """
<section class="card span2"><header>5-INCH FREESTYLE &middot; CHANGES</header><div class="cb"><table>
<tr><th>Parameter</th><th>On the vehicle</th><th>Preset</th></tr>
<tr><td class="mono">RATE_RP_P</td><td class="mono">0.150</td><td class="mono">0.075</td></tr>
<tr><td class="mono">RATE_RP_I</td><td class="mono">0.200</td><td class="mono">0.100</td></tr>
<tr><td class="mono">RATE_RP_D</td><td class="mono">0.003</td><td class="mono">0.0015</td></tr>
<tr><td class="mono">RATE_Y_P</td><td class="mono">0.200</td><td class="mono">0.100</td></tr>
<tr><td class="mono">RATE_Y_I</td><td class="mono">0.100</td><td class="mono">0.050</td></tr>
<tr><td class="mono">THR_HOVER</td><td class="mono">0.500</td><td class="mono">0.400</td></tr></table></div>
<div class="cardbar"><button class="btn primary">Apply (6)</button><button class="btn">Close</button><span class="note">Applied values are staged; Save writes them and shows each answer.</span></div></section></div>""")


def osdgrid():
    els = [(1, 1, "12.6V"), (24, 1, "RSSI 99"), (1, 14, "00:42"), (12, 7, "&#8212;+&#8212;"), (23, 14, "3.2A"), (13, 2, "STAB")]
    cells = "".join(f'<div style="position:absolute;left:{c*20}px;top:{r*28}px;padding:2px 4px;font-family:var(--mono);color:#fff;'
                    f'border:1px {"dashed var(--accent)" if i == 3 else "solid rgba(255,255,255,.5)"};background:rgba(0,0,0,.35)">{t}</div>'
                    for i, (c, r, t) in enumerate(els))
    return (f'<div style="position:relative;width:600px;height:448px;background:linear-gradient(160deg,#5b7486,#38424a 55%,#4b3c2c);'
            f'background-image:linear-gradient(160deg,#5b7486,#38424a 55%,#4b3c2c),repeating-linear-gradient(90deg,rgba(255,255,255,.07) 0 1px,transparent 1px 20px);'
            f'outline:1px solid var(--line)">{cells}'
            f'<div style="position:absolute;left:0;right:0;top:364px;bottom:0;background:repeating-linear-gradient(45deg,rgba(0,0,0,.45) 0 6px,transparent 6px 12px)"></div>'
            f'<div style="position:absolute;right:6px;top:370px;font-size:var(--fs-1);color:#fff">rows 13&ndash;15: not on an NTSC screen</div></div>')


PAGES["osd-layout"] = ("OSD layout", "Place what the goggles show. Changes reach the goggles after Save.", '<span class="chip live">COMPONENT 157</span>', f"""
<div class="cards"><section class="card span2"><header>SCREEN 30 &times; 16<span class="chip">PAL &middot; preview NTSC</span></header><div class="cb" style="overflow:auto">{osdgrid()}
<p class="note">Drag an element or use the arrow keys. Dashed outline = changed, not saved.</p></div>
<div class="cardbar"><button class="btn primary">Save (1)</button><button class="btn">Revert</button><span class="note">Crosshair: column 12, row 7 &rarr; column 13, row 7</span></div></section>
<section class="card"><header>ELEMENTS</header><div class="cb">
<h4 class="note" style="margin:4px 0">FLIGHT</h4>
<div class="row"><input type="checkbox" checked><span>Crosshair</span><span class="mono note">13, 7 &middot; changed</span></div>
<div class="row"><input type="checkbox" checked><span>Mode</span><span class="mono note">13, 2</span></div>
<h4 class="note" style="margin:8px 0 4px">BATTERY</h4>
<div class="row"><input type="checkbox" checked><span>Pack voltage</span><span class="mono note">1, 1</span></div>
<div class="row"><input type="checkbox" checked><span>Current</span><span class="mono note">23, 14</span></div>
<h4 class="note" style="margin:8px 0 4px">LINK AND TIME</h4>
<div class="row"><input type="checkbox" checked><span>Link quality</span><span class="mono note">24, 1</span></div>
<div class="row"><input type="checkbox" checked><span>Flight time</span><span class="mono note">1, 14</span></div>
<div class="row"><span>Video</span><select class="btn"><option>Auto</option><option>PAL</option><option>NTSC</option></select></div>
<div class="row"><span>Reset layout</span><button class="btn" disabled>Defaults</button><span class="chip gap">GAP F-10</span></div></div></section></div>""")


def radios(name, opts, sel, default):
    rows = "".join(
        f'<label class="radio"><input type="radio" name="{name}"{" checked" if i == sel else ""}><span><b>{i} &middot; {t}'
        f'{" <span class=chip>vehicle default</span>" if i == default else ""}</b><span class="note">{d}</span></span></label>'
        for i, (t, d) in enumerate(opts))
    return rows


PAGES["safety"] = ("Safety", "What the vehicle does when something goes wrong, and when motors may spin.", '<span class="chip live">PARAMETERS</span>', f"""
<div class="cards">
<section class="card"><header>CRASH GUARD IN THE AIR &middot; CRASH_AIR</header><div class="cb">{radios("ca", [
    ("Off", "No tilt cut-off."),
    ("Launch window", "Tilt beyond 60&deg; for 0.3 s disarms, from arming to 4 s after take-off, self-levelling modes."),
    ("Whole flight", "As 1, for the whole flight in the self-levelling modes."),
    ("Whole flight + Manual launch", "As 2, and in Manual during the launch window.")], 1, 0)}</div>
<div class="cardbar"><span class="mono">CRASH_AIR 0 &rarr; 1 &middot; changed</span></div></section>
<section class="card"><header>GUARDS ON THE GROUND &middot; CRASH_GND</header><div class="cb">{radios("cg", [
    ("Off", "No ground guards."),
    ("No take-off", "Disarms when no take-off follows within 10 s of arming."),
    ("+ impact and upside down", "As 1; an impact latches landed; upside down for 1 s disarms."),
    ("+ impact disarms", "As 2, but an impact disarms.")], 1, 0)}</div>
<div class="cardbar"><span class="mono">CRASH_GND 0 &rarr; 1 &middot; changed</span></div></section>
<section class="card"><header>LAUNCH AND AIRMODE</header><div class="cb">
<label class="radio"><input type="checkbox" checked><span><b>Launch control &middot; LAUNCH_CTL <span class="chip">vehicle default</span></b>
<span class="note">On the ground, at zero throttle, the sticks can lean or yaw the vehicle.</span></span></label>
<div class="caution" style="margin:6px 0 10px">&#9670; On: a stick move on the ground can spin the motors up. Keep clear of the propellers.</div>
{radios("am", [("Thrust only lowered", "Roll and pitch give way at low thrust."),
               ("Roll and pitch may raise thrust", "Yaw never raises it."),
               ("Yaw too", "Full authority at zero throttle on every axis. Asks first.")], 2, 2)}</div>
<div class="cardbar"><span class="note">AIRMODE default: the book says 2 and 0 in two places (F-12)</span></div></section>
<section class="card"><header>FAILSAFE CHAIN</header><div class="cb">
<div class="row"><span>RC lost for</span><b class="mono">RC_TIMEOUT_T 0.5 s</b></div>
<div class="row"><span>then Hold</span><b class="mono">FS_HOLD_T 2 s</b></div>
<div class="row"><span>then Return at</span><b class="mono">RTL_RETURN_ALT 30 m</b></div>
<div class="row"><span>then Land, Disarm</span><b class="mono">DISARM_IDLE_T 2 s</b></div></div></section>
<section class="card full"><div class="cardbar"><button class="btn primary">Save (2)</button><button class="btn">Revert</button>
<span class="note">Each value shows the vehicle's answer after Save; nothing is sent before.</span></div></section></div>""")


INDEX = [("overview", "Overview", "3D attitude, sensors, checklist, setup progress"),
         ("setup-flow", "Setup flow", "wizard; step 3 motor order and direction shown"),
         ("radio", "Radio", "16 live channel bars, sticks, mapping"),
         ("actuators", "Actuators", "geometry with Identify & assign, outputs by group, testing with idle (redesign 2026-11-29)"),
         ("sensors", "Sensors and calibration", "live graphs (gyro now, others gap F-1), calibrations"),
         ("firmware", "Firmware", "load file, one Flash with one progress bar, Recovery collapsed (redesign 2026-11-29)"),
         ("terminal", "Terminal", "commands, diff, dump, restore with a diff table"),
         ("presets", "Frame presets", "by frame size, with the changes table"),
         ("osd-layout", "OSD layout", "grid over a sample background, element palette, NTSC rows"),
         ("safety", "Safety", "CRASH_AIR, CRASH_GND, LAUNCH_CTL, AIRMODE, failsafe chain")]


def main():
    for key, (title, purpose, chip, body) in PAGES.items():
        (OUT / f"{key}.html").write_text(shell(key, title, purpose, chip, body), encoding="utf-8")
    items = "".join(f'<li><a href="{k}.html">{t}</a> <span class="dim">&mdash; {d}</span>'
                    f'{f" &middot; <a href=png/{k}.png>PNG</a>" if (OUT / "png" / f"{k}.png").exists() else ""}</li>'
                    for k, t, d in INDEX)
    (OUT / "index.html").write_text(f"""<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!doctype html><html lang="en" data-theme="dark"><head><meta charset="utf-8"><title>OxiDeck configurator mockups</title>
<style>{TOKENS}body{{margin:0;padding:24px 32px;background:var(--bg-0);color:var(--text);font:16px/1.5 var(--font)}}
a{{color:var(--accent)}}li{{margin:6px 0}}.dim{{color:var(--text-dim)}}</style></head><body>
<h1>OxiDeck configurator-style SETUP: mockups</h1>
<p class="dim">Static, self-contained pages for the owner's review. Design: <a href="../configurator-design.md">configurator-design.md</a>.
Values are examples; nothing here talks to a vehicle.</p><ul>{items}</ul></body></html>""", encoding="utf-8")


if __name__ == "__main__":
    main()
