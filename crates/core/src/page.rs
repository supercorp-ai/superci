//! HTML for the dashboard `superci` serves on the user's machine (the online control plane has no pages).
use crate::io::Response;

pub fn esc(s: &str) -> String {
    s.chars().map(|c| match c { '&' => "&amp;".into(), '<' => "&lt;".into(), '>' => "&gt;".into(), '"' => "&quot;".into(), '\'' => "&#39;".into(), c => c.to_string() }).collect()
}

/// The look of supercov's reports (shared with supercov.com): warm paper, white cards, tight ink type, mono labels,
/// orange for work left, blue for what you can act on.
const STYLE: &str = r#":root{color-scheme:light;--bg:#f2f1ed;--bg-deep:#e9e8e3;--card:#fff;--card-2:#f6f5f2;--ink:#10141c;--muted:#59627a;--faint:#8d95a8;
--rule:rgba(16,20,28,.12);--rule-soft:rgba(16,20,28,.07);--accent:#0071e3;--accent-hover:#0062c4;--accent-soft:#e6f0fd;--open:#e0680a;--open-ink:#b44f00;--open-soft:#fbead9;
--good:#1f8a4c;--good-fill:#2fb35f;--good-soft:#e3f5ea;--bad:#c8321f;--bad-fill:#e5442f;--bad-soft:#fde9e6;--pick-last:#eaf2fd;--sk:#ecebe6;--sk-hi:rgba(255,255,255,.65);
--shadow:0 1px 2px rgba(16,20,28,.05),0 14px 34px rgba(16,20,28,.07);
--sans:-apple-system,BlinkMacSystemFont,"Helvetica Neue",Helvetica,Arial,sans-serif;
--mono:ui-monospace,SFMono-Regular,"SF Mono",Menlo,Monaco,Consolas,"Liberation Mono","Courier New",monospace}
:root[data-theme=dark]{color-scheme:dark;--bg:#0b0b0c;--bg-deep:#050506;--card:#141415;--card-2:#1c1c1e;--ink:#f5f5f7;--muted:#a1a1a6;--faint:#8e8e93;
--rule:rgba(255,255,255,.15);--rule-soft:rgba(255,255,255,.09);--accent:#2997ff;--accent-hover:#52abff;--accent-soft:rgba(41,151,255,.16);--open:#ff9f0a;--open-ink:#ffb340;--open-soft:rgba(255,159,10,.15);
--good:#32d74b;--good-fill:#30d158;--good-soft:rgba(50,215,75,.15);--bad:#ff6961;--bad-fill:#ff453a;--bad-soft:rgba(255,69,58,.16);--pick-last:#0f1d2e;--sk:#1c1c1e;--sk-hi:rgba(255,255,255,.06);--shadow:0 1px 2px rgba(0,0,0,.5),0 14px 34px rgba(0,0,0,.45)}
*,*::before,*::after{box-sizing:border-box}svg.ph{width:16px;height:16px;flex:none;fill:currentColor}html{min-width:320px;background:var(--bg);-webkit-text-size-adjust:100%}
body{margin:0;color:var(--ink);background:var(--bg);font:400 14px/1.5 var(--sans);letter-spacing:-.006em;-webkit-font-smoothing:antialiased}
button,input,select{font:inherit;color:inherit;letter-spacing:inherit}button{border:0;background:none;padding:0;text-align:left;cursor:pointer}
a{color:var(--accent);text-decoration:none}h1,h2,h3{margin:0;font-weight:600;letter-spacing:-.035em;line-height:1.05}
::selection{background:#ffd9b0;color:#10141c}:focus-visible{outline:2px solid var(--accent);outline-offset:3px;border-radius:4px}
code{font:12px var(--mono);overflow-wrap:anywhere}form{display:inline}p{margin:0}
.rail{display:flex;align-items:center;gap:9px;margin:26px 8px 10px;font:600 11px/1 var(--mono);letter-spacing:.14em;text-transform:uppercase;color:var(--faint)}
.rail::before{content:"";width:16px;height:1px;background:currentColor;opacity:.6}
.pill{display:inline-flex;align-items:center;gap:6px;height:24px;padding:0 10px;border-radius:999px;font-size:12px;font-weight:600;white-space:nowrap;color:var(--muted);background:var(--card-2)}
.pill.good{color:var(--good);background:var(--good-soft)}.pill.open{color:var(--open-ink);background:var(--open-soft)}.pill.bad{color:var(--bad);background:var(--bad-soft)}.pill.accent{color:var(--accent);background:var(--accent-soft)}
.pill i{width:6px;height:6px;border-radius:50%;background:currentColor}
.button{display:inline-flex;align-items:center;justify-content:center;gap:8px;height:36px;padding:0 16px;border-radius:10px;color:#fff;background:var(--ink);font-size:13px;font-weight:550;box-shadow:0 1px 2px rgba(16,20,28,.16);transition:transform .18s cubic-bezier(.2,.7,.3,1),background .18s;white-space:nowrap}
.button:hover{background:#000;transform:translateY(-1px)}:root[data-theme=dark] .button{color:#10141c;background:#fff}
.button.primary,:root[data-theme=dark] .button.primary{color:#fff;background:var(--accent)}.button.primary:hover{background:var(--accent-hover)}
.button.secondary,:root[data-theme=dark] .button.secondary{color:var(--ink);background:var(--card);border:1px solid var(--rule);box-shadow:0 1px 2px rgba(16,20,28,.05)}.button.secondary:hover{background:var(--card-2)}
.chip{display:inline-flex;align-items:center;justify-content:center;gap:6px;min-height:30px;padding:5px 12px;border:1px solid var(--rule);border-radius:999px;background:var(--card);color:var(--ink);font-size:12px;font-weight:500;box-shadow:0 1px 2px rgba(0,0,0,.03);white-space:nowrap}
.chip:hover{background:var(--card-2);border-color:var(--faint)}
input[type=text],input[type=password],select{height:36px;padding:0 12px;border:1px solid var(--rule);border-radius:10px;background:var(--card);color:var(--ink)}
.layout{min-height:100vh;display:grid;grid-template-columns:264px minmax(0,1fr)}
.side{position:sticky;top:0;height:100vh;display:flex;flex-direction:column;padding:20px 14px 16px;border-right:1px solid var(--rule-soft);background:var(--bg-deep);overflow-y:auto}
.brand{display:flex;align-items:center;gap:8px;padding:0 8px;font-size:15px;font-weight:620;letter-spacing:-.035em}.brand>span{flex:1}.mark{width:22px;height:22px}
.toggle{width:28px;height:28px;display:grid;place-items:center;border-radius:8px;color:var(--faint)}.toggle:hover{color:var(--ink);background:var(--card)}
.toggle svg{width:16px;height:16px;fill:none;stroke:currentColor;stroke-width:1.75;stroke-linecap:round;stroke-linejoin:round}
.item{width:100%;display:grid;gap:4px;padding:11px 12px;border:1px solid transparent;border-radius:12px;color:var(--muted)}
a.item:hover{color:var(--ink);background:var(--card)}.item[aria-current=true]{color:var(--ink);background:var(--card);border-color:var(--rule-soft);box-shadow:var(--shadow)}
.item-top{display:flex;align-items:center;gap:8px;font-size:13px;font-weight:600;color:var(--ink);letter-spacing:-.015em}.item-top>span:not(.dot):not(.pill){flex:1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.dot{flex:0 0 7px}
.item-sub{font:500 10.5px/1.3 var(--mono);color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.side-foot{margin-top:auto;padding:16px 8px 0;display:grid;gap:10px}.side-foot .signed{font:500 10.5px/1.4 var(--mono);color:var(--faint)}
.nav{display:grid;gap:2px;margin-top:26px}.nav a{display:flex;align-items:center;gap:10px;padding:9px 10px;border-radius:10px;color:var(--muted);font-size:13.5px;font-weight:550;letter-spacing:-.015em}
.nav a:hover{color:var(--ink);background:var(--card)}.nav a[aria-current=true]{color:var(--ink);background:var(--card);box-shadow:var(--shadow)}
.nav svg{width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round;flex:0 0 17px}
.nav .count{margin-left:auto;font:500 10.5px var(--mono);color:var(--faint)}
.page-title{font-size:26px;letter-spacing:-.035em}
.main{width:100%;max-width:1180px;min-width:0;margin:0 auto;padding:0 clamp(24px,4.5vw,64px) 96px}
.bar{display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:10px 16px;padding:16px 0 14px}
.tabs{display:flex;gap:2px;padding:3px;border-radius:999px;background:var(--bg-deep);border:1px solid var(--rule-soft)}
.tab{padding:7px 14px;border-radius:999px;color:var(--muted);font-size:12.5px;font-weight:600;white-space:nowrap}.tab:hover{color:var(--ink)}
.tab[aria-selected=true]{color:var(--ink);background:var(--card);box-shadow:0 1px 2px rgba(16,20,28,.08),0 3px 10px rgba(16,20,28,.06)}
.context{display:flex;flex-wrap:wrap;align-items:center;gap:8px 0;margin:6px 0 22px;color:var(--muted);font-size:12.5px}.context>*+*::before{content:"·";margin:0 10px;color:var(--faint)}
.context code{color:var(--ink)}.cards{display:grid;gap:20px}
.card{display:flex;flex-direction:column;gap:16px;min-width:0;padding:24px;border:1px solid var(--rule-soft);border-radius:16px;background:var(--card);box-shadow:var(--shadow)}
.card.missing{background:transparent;border:1px dashed var(--rule);box-shadow:none}
.card-head{display:flex;align-items:center;justify-content:space-between;gap:12px;min-height:30px}.card-head h2{font-size:15px;letter-spacing:-.015em}
.figures{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:24px}
.figure-number{font-size:40px;font-weight:600;line-height:.95;letter-spacing:-.05em;font-variant-numeric:tabular-nums}.figure-number.open{color:var(--open-ink)}.figure-number.none{color:var(--faint)}
.figure-unit{margin-top:8px;color:var(--muted);font-size:13px}.figure-unit .compare{display:block;margin-top:4px;color:var(--faint);font-size:12px}
.rows{display:grid}.row{display:grid;grid-template-columns:8px minmax(0,1fr) auto;gap:12px;align-items:center;padding:11px 12px;min-height:48px;border-radius:9px}
.row:hover{background:var(--card-2)}.row-name{display:block;overflow:hidden;font-size:13px;font-weight:600;letter-spacing:-.015em;text-overflow:ellipsis;white-space:nowrap}
.row-sub{display:block;margin-top:2px;color:var(--faint);font-size:11.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.row-end{display:flex;align-items:center;gap:10px;flex-wrap:wrap;justify-content:flex-end}.mono{font:500 11px/1 var(--mono);color:var(--muted);font-variant-numeric:tabular-nums;white-space:nowrap}
.dot{width:7px;height:7px;border-radius:50%;background:var(--faint)}.dot.good{background:var(--good-fill)}.dot.open{background:var(--open)}.dot.bad{background:var(--bad-fill)}.dot.accent{background:var(--accent)}
.note{color:var(--muted);font-size:12.5px}.empty{padding:28px 12px;text-align:center;color:var(--muted)}
.plain{max-width:640px;margin:0 auto;padding:64px 24px}.msg{max-width:440px;margin:12vh auto 0;display:grid;justify-items:center;text-align:center;gap:0}.msg .msg-mark{margin-bottom:22px}.msg h1{font-size:22px;font-weight:600;letter-spacing:-.01em;margin:0 0 8px}.msg-text{margin:0;color:var(--muted);font-size:14px;line-height:1.6}.msg-text code{font-size:12.5px;padding:1px 5px;border-radius:5px;background:var(--card-2);color:var(--ink)}.msg-do{margin-top:24px;display:flex;flex-wrap:wrap;gap:10px;justify-content:center;width:100%}.msg-cmd{display:flex;align-items:center;gap:10px;width:100%;padding:10px 10px 10px 14px;border:1px solid var(--rule-soft);border-radius:11px;background:var(--card);font:12.5px/1.4 ui-monospace,SFMono-Regular,Menlo,monospace;text-align:left}.msg-cmd span{flex:1;color:var(--ink)}.msg-cmd span::before{content:"$ ";color:var(--faint)}.plain h1{font-size:26px;margin-bottom:12px}
body>.wait{display:grid;place-items:center;min-height:100vh;text-align:center;padding:24px}body>.wait .mark{width:34px;height:34px;margin:0 auto 18px}body>.wait h1{font-size:22px;margin-bottom:8px}body>.wait p{color:var(--muted)}
/* A command's last page in the browser: what was done, its mark with a check drawn on, nothing to press. (The page's own: a set-up step that is done is called the same.) */
body>.done{display:grid;place-items:center;min-height:100vh;padding:24px;text-align:center}body>.done>div{display:grid;justify-items:center;max-width:420px}
.done-mark{position:relative;display:grid;place-items:center;width:84px;height:84px;margin-bottom:26px;border-radius:24px;background:var(--card);border:1px solid var(--rule);box-shadow:var(--shadow);animation:done-in .5s cubic-bezier(.2,.9,.3,1.2) both}
.done-mark>.logo{border-radius:12px}.done-mark>.mark{width:40px;height:40px}
.done-check{position:absolute;right:-9px;bottom:-9px;display:grid;place-items:center;width:30px;height:30px;border-radius:50%;background:var(--good-fill);color:#fff;border:3px solid var(--bg);animation:done-in .4s .25s cubic-bezier(.2,.9,.3,1.4) both}
.done-check svg{width:15px;height:15px;fill:none;stroke:currentColor;stroke-width:3.2;stroke-linecap:round;stroke-linejoin:round;stroke-dasharray:22;stroke-dashoffset:22;animation:done-draw .35s .45s ease-out forwards}
body>.done h1{font-size:28px;letter-spacing:-.035em;margin-bottom:10px}body>.done p{max-width:32ch;color:var(--muted);font-size:15.5px;line-height:1.5}body>.done .done-foot{margin-top:30px;color:var(--faint);font:500 12px/1.4 var(--mono)}.done-go{display:grid;gap:10px;justify-items:center;margin-top:26px}
@keyframes done-in{from{opacity:0;transform:scale(.8)}}@keyframes done-draw{to{stroke-dashoffset:0}}
/* Overview: the period in the bar; four figures on the page, ruled apart; the latest runs. */
.bar .seg-links{padding:2px;gap:1px;border-radius:22px;border:1px solid var(--stroke);background:var(--card-2)}
.bar .seg-links a{height:22px;min-width:45px;justify-content:center;padding:0 13px;border-radius:20px;font-size:var(--label);font-weight:455;color:var(--muted)}
.bar .seg-links a:hover{background:var(--pressed);color:var(--ink)}
.bar .seg-links a.on{background:var(--bg);color:var(--ink);font-weight:580;box-shadow:0 1px 5px #0000001f}
:root[data-theme=dark] .bar .seg-links a.on{background:#fafafa;color:#0c0c0d}
.ov-figures{display:grid;gap:14px;padding-bottom:20px;border-bottom:1px solid var(--rule)}
.ov-figures .kpis,.ov-figures .kpis.four{grid-template-columns:repeat(4,minmax(0,1fr));gap:0;padding:0}
.ov-figures .kpi{display:flex;flex-direction:column;padding:0 clamp(14px,1.9vw,38px)}.ov-figures .kpi:first-child{padding-left:0}.ov-figures .kpi:last-child{padding-right:0}
.ov-figures .kpi+.kpi{border-left:1px solid var(--rule)}
.ov-figures .kpi-cap{order:-1;margin:0;font-size:var(--label);font-weight:430;color:var(--strong)}.ov-figures .kpi-cap::first-letter{text-transform:uppercase}
.ov-figures .kpi-num{font-size:26px;font-weight:620;letter-spacing:-1.1px;line-height:1.24;margin:4px 0 7px}
.ov-figures .spark{height:27px;margin:0}.ov-figures .spark .base{stroke:none}.ov-figures .spark .z{fill:var(--track)}
.ov-figures .kpi-sub{min-height:0;margin-top:7px;font-size:var(--small);color:var(--muted);white-space:nowrap}
.ov-figures .gh-mark{padding:0;background:none;font-size:var(--small);font-weight:455}.ov-figures .gh-mark .good-text{color:var(--good)}
.ov-figures .gh-pop{background:var(--bg);box-shadow:var(--pop);border-radius:10px}
.ov-figures .sub-block{display:flex;align-items:center;flex-wrap:wrap;gap:8px 18px;padding:0;border:0}
.ov-figures .sub-block h3{font-size:var(--small);font-weight:455;color:var(--faint);letter-spacing:-.2px}.ov-figures .split{display:none}
.ov-figures .split-legend{gap:6px 18px;font-size:var(--small)}.ov-figures .split-item>i{display:none}.ov-figures .split-item strong{font-weight:500}
.sec-head{display:flex;align-items:center;justify-content:space-between;gap:12px;margin:6px 0 10px}.sec-head h2{font-size:19px}
.ov-runs{display:grid}
.ov-foot{margin-top:16px}
/* (Icons in a menu's rows and the No runs rows, in the faint colour of the rows' other icons.) */
.sample-pick .menu-pop a>svg.ph,.wf-name svg.ph[data-i=FileCode]{color:var(--faint)}
/* (Routing's notes above its runners stand apart from the heading above and the table below.) */
.route-runners>.waiting{margin:4px 0 14px}
/* Runs as rows, each opening in place on its jobs along one time axis. */
.rt{--cols:minmax(0,1.36fr) minmax(0,1.08fr) minmax(0,.98fr) minmax(76px,.69fr) minmax(110px,1fr) 74px 68px 82px;--gap:13px;--bleed:15px}
.rt-head,.rec-row{display:grid;grid-template-columns:var(--cols);gap:var(--gap);align-items:center}
.rt-head{height:32px;padding:0 var(--bleed);margin:0 calc(-1*var(--bleed));color:var(--faint);font-size:var(--label);border-bottom:1px solid var(--rule-soft)}
.rt .fig{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap}
.rec{position:relative;margin:0 calc(-1*var(--bleed));border-radius:13px}
.rec:not([open])::after{content:"";position:absolute;inset:auto var(--bleed) 0;height:1px;background:var(--rule-soft);pointer-events:none}
.rec-row{height:43px;padding:0 var(--bleed);border-radius:13px;list-style:none;cursor:pointer;color:var(--strong);transition:background .12s}
.rec-row::-webkit-details-marker{display:none}
.rec:not([open]):hover>.rec-row{background:var(--card-2)}
.rec[open]{margin:4px calc(-1*var(--bleed));background:var(--card);box-shadow:inset 0 0 0 1px var(--rule)}
.rec[open]>.rec-row{background:var(--card-2);box-shadow:inset 0 0 0 1px var(--rule)}
.rec-row>span{display:flex;align-items:center;gap:7px;min-width:0;white-space:nowrap}
.rec-row>span>span,.rec-row strong{overflow:hidden;text-overflow:ellipsis}
.rec-row strong{font-weight:560;color:var(--ink)}
.rec-row svg.ph{width:15px;height:15px;flex:none;fill:currentColor;color:var(--faint)}
.rec-row .logo,.tl .logo{border-radius:4px}
svg.ph.st{width:15px;height:15px;flex:none;fill:currentColor}.ph.st.good{color:var(--good-fill)}.ph.st.bad{color:var(--bad-fill)}.ph.st.wait{color:var(--open)}.ph.st.none{color:var(--faint)}
.ph.st.run{color:var(--blue);animation:spin 1.2s linear infinite}
.jobs-n{display:inline-flex;align-items:center;gap:8px}.jobs-n>span:first-child{min-width:1ch;text-align:right}
.jchecks{display:flex;gap:2px;width:clamp(39px,3.8vw,65px);height:5px}.jchecks i{flex:1;height:100%;min-height:0;padding:0;display:block;border-radius:3px;background:var(--track)}
.jchecks .good{background:var(--good-fill)}.jchecks .bad{background:var(--bad-fill)}.jchecks .run{background:var(--blue)}.jchecks .wait{background:var(--open)}
.provs{display:inline-flex;align-items:center;gap:6px;min-width:0}.provs .one{overflow:hidden;text-overflow:ellipsis}
.pm{display:inline-flex;flex:none}.pn{display:inline-flex;align-items:center;gap:5px;margin-right:4px}.pn.more{color:var(--muted)}
.rec-open{padding:8px var(--bleed) 11px calc(var(--bleed) + 25px);font-size:var(--label)}
.tl{display:grid;margin:0 -8px;--tl:minmax(0,1fr) minmax(0,.93fr) 52px 63px minmax(112px,2.4fr) 70px}
.tl-row{display:grid;grid-template-columns:var(--tl);gap:clamp(12px,1.35vw,22px);align-items:center;height:30px;padding:0 8px;border-radius:8px;color:var(--strong);text-decoration:none}
a.tl-row:hover{background:var(--card-2)}
.tl-head{height:23px;color:var(--faint);font-size:var(--small)}
.tl-row>span{display:flex;align-items:center;gap:7px;min-width:0;white-space:nowrap}.tl-row>span>span{overflow:hidden;text-overflow:ellipsis}
.tl-row>.fig{justify-content:flex-end}
.wait-key{display:inline-block;width:10px;height:7px;margin-right:5px;border-radius:3px;background:var(--hatch)}
.tl-scale{justify-content:space-between}
.tl-bar{position:relative;align-self:stretch}
.tl-bar::before{content:"";position:absolute;inset:0;border-inline:1px solid var(--stroke);background:linear-gradient(90deg,transparent calc(50% - .5px),var(--rule) calc(50% - .5px),var(--rule) calc(50% + .5px),transparent calc(50% + .5px));pointer-events:none}
.track{position:relative;z-index:1;display:flex;height:9px;min-width:2px;overflow:hidden;border-radius:4px}
.track i{background:var(--hatch)}.track b{background:var(--blue)}.track.failed b{background:var(--bad-fill)}.track.quiet b{background:var(--faint)}
.track.failed i{background:repeating-linear-gradient(130deg,var(--bad-fill) 0 1px,var(--bad-soft) 1px 3px)}
.tl-foot{display:flex;align-items:center;justify-content:flex-end;gap:8px 14px;min-height:28px;margin-top:8px}
.tl-note{display:flex;align-items:center;gap:10px;margin-right:auto;min-width:0;font-size:var(--small);color:var(--muted)}
.tl-note.bad{color:var(--bad)}.tl-note.bad>span{font:var(--small)/1.5 var(--mono);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.button.xs{height:25px;padding:0 9px;gap:5px;border-radius:7px;font-size:var(--small);font-weight:470;flex:none}.button.xs svg.ph{width:14px;height:14px;fill:currentColor}
:root{--hatch:repeating-linear-gradient(130deg,#898992 0 1px,#dedee2 1px 3px)}:root[data-theme=dark]{--hatch:repeating-linear-gradient(130deg,#838389 0 1px,#38383c 1px 3px)}
@media (max-width:1180px){.rt{--gap:11px;--bleed:12px;--cols:minmax(0,1.36fr) minmax(0,1.08fr) minmax(0,.98fr) minmax(70px,.69fr) minmax(100px,1fr) 62px 61px 65px}}
@media (max-width:900px){.rt{--cols:minmax(0,1.5fr) minmax(0,1fr) 60px minmax(90px,1fr) 56px 56px}.rt .c-br,.rt-head>span:nth-child(3),.rt .rec-row>span:last-child,.rt-head>span:last-child{display:none}.ov-figures .kpis,.ov-figures .kpis.four{grid-template-columns:repeat(2,minmax(0,1fr));row-gap:18px}.ov-figures .kpi:nth-child(3){border-left:0;padding-left:0}}
/* A run's page: back and its links above; its name, state and where it is from; four figures; its jobs. */
.bar.crumbs{padding-bottom:18px}.crumb{display:inline-flex;align-items:center;gap:7px;color:var(--muted);font-size:12.5px}.crumb:hover{color:var(--ink)}.crumb svg.ph,.button svg.ph{width:15px;height:15px;fill:currentColor}
.title-line{display:flex;align-items:center;gap:12px;margin-bottom:8px}.title-line .page-title{font-size:26px}
.meta-line{display:flex;flex-wrap:wrap;align-items:center;gap:6px 18px;color:var(--muted);font-size:12.5px;padding-bottom:20px;border-bottom:1px solid var(--rule)}
.meta-line>span{display:inline-flex;align-items:center;gap:6px}.meta-line svg.ph{width:15px;height:15px;fill:currentColor;color:var(--faint)}.meta-line .logo{border-radius:4px}
.stats{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));padding:16px 0 18px;margin-bottom:22px;border-bottom:1px solid var(--rule)}
.stat{display:grid;gap:5px;padding:0 clamp(14px,1.9vw,38px);min-width:0}.stat:first-child{padding-left:0}.stat+.stat{border-left:1px solid var(--rule)}
.stat>span{font-size:var(--label);color:var(--strong)}.stat>strong{display:flex;align-items:center;gap:7px;font-size:19px;font-weight:600;letter-spacing:-.6px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.stat svg.ph{width:16px;height:16px;fill:currentColor;color:var(--faint);flex:none}
.sec-head .count{color:var(--faint);font-size:14px;font-weight:455;margin-left:4px}
.sec-tools{display:flex;align-items:center;gap:12px}
.find{display:inline-flex;align-items:center;gap:7px;height:28px;padding:0 10px;border:1px solid var(--stroke);border-radius:8px;background:var(--card-2);color:var(--faint)}
.find svg.ph{width:14px;height:14px;fill:currentColor}.find input,.find input[type=search]{height:26px;width:150px;border:0;padding:0;background:none;outline:none}
.jt2{--jt:minmax(0,1.2fr) minmax(0,.95fr) minmax(0,1fr) 46px 58px minmax(120px,2fr) 66px 84px;--bleed:12px}
.jrow{display:grid;grid-template-columns:var(--jt);gap:clamp(10px,1.2vw,18px);align-items:center;height:41px;padding:0 var(--bleed);border-radius:11px;color:var(--strong);list-style:none;cursor:pointer}
.jrow::-webkit-details-marker{display:none}.jrow.j-head{height:30px;cursor:default;color:var(--faint);font-size:var(--label);margin:0 calc(-1*var(--bleed))}
.jrow>span{display:flex;align-items:center;gap:7px;min-width:0;white-space:nowrap}.jrow>span>span{overflow:hidden;text-overflow:ellipsis}.jrow>.fig{justify-content:flex-end;font-variant-numeric:tabular-nums}
.jrec{position:relative;margin:0 calc(-1*var(--bleed));border-radius:13px}
.jrec:not([open])::after{content:"";position:absolute;inset:auto var(--bleed) 0;height:1px;background:var(--rule-soft);pointer-events:none}
.jrec:not([open]):hover>.jrow{background:var(--card-2)}
.jrec[open]{margin:4px calc(-1*var(--bleed));background:var(--card);box-shadow:inset 0 0 0 1px var(--rule)}.jrec[open]>.jrow{background:var(--card-2);box-shadow:inset 0 0 0 1px var(--rule)}
.j-name{color:var(--ink);font-weight:500}.j-open{justify-content:flex-end}
.open-job{display:inline-flex;align-items:center;gap:5px;height:25px;padding:0 9px;border-radius:7px;color:var(--strong);font-size:var(--small);white-space:nowrap}
.open-job svg.ph{width:13px;height:13px;fill:currentColor}.open-job:hover,.jrec[open] .open-job{background:var(--ink);color:var(--bg)}
.pv{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:28px;padding:14px var(--bleed) 16px;font-size:var(--label)}
.pv-side{display:grid;align-content:start;gap:10px;min-width:0}.pv-side+.pv-side{padding-left:26px;border-left:1px solid var(--rule)}
.pv-title{display:flex;align-items:center;gap:8px}.pv-title svg.ph{width:15px;height:15px;fill:currentColor}.pv-title strong{font-weight:560}
.pv-pick{display:flex;align-items:center;gap:9px;height:34px;padding:0 10px;border-radius:9px;background:var(--card-2)}.pv-pick .faint{margin-left:auto;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.pv-line{display:flex;align-items:center;gap:7px;color:var(--muted)}.pv-line svg.ph{width:14px;height:14px;fill:currentColor;color:var(--faint)}.pv-line strong{color:var(--ink);font-weight:500}
.pv-took{display:flex;align-items:baseline;justify-content:space-between;gap:12px}.pv-took>strong{font-size:19px;font-weight:600;letter-spacing:-.6px}
.pv-legend{display:flex;gap:14px;color:var(--muted);font-size:var(--small)}.run-key{display:inline-block;width:8px;height:8px;margin-right:5px;border-radius:50%;background:var(--blue)}
.track.wide{width:100%;height:7px}
.pv-times{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:8px}.pv-times>div{display:grid;gap:3px}.pv-times span{color:var(--faint);font-size:var(--small)}.pv-times strong{font-weight:500}.pv-times>div:last-child{text-align:right}
.foot-note{margin:16px 0 0;color:var(--faint);font-size:var(--small)}
@media (max-width:1100px){.jt2{--jt:minmax(0,1.2fr) minmax(0,1fr) 46px 58px minmax(90px,1.6fr) 60px 80px}.j-mach,.j-head>span:nth-child(3){display:none!important}.pv{grid-template-columns:1fr}.pv-side+.pv-side{padding:14px 0 0;border-left:0;border-top:1px solid var(--rule)}}
@media (prefers-reduced-motion:reduce){.done-mark,.done-check{animation:none}.done-check svg{animation:none;stroke-dashoffset:0}}
.spinner{width:26px;height:26px;margin:22px auto 0;border:3px solid var(--rule);border-top-color:var(--accent);border-radius:50%;animation:spin .8s linear infinite}@keyframes spin{to{transform:rotate(360deg)}}@media (prefers-reduced-motion:reduce){.spinner{animation:none}}
.sk{height:14px;margin:10px 0;border-radius:7px;background:var(--sk) linear-gradient(90deg,transparent 30%,var(--sk-hi) 50%,transparent 70%) no-repeat;background-size:200% 100%;background-position:150% 0;animation:shimmer 1.8s ease-in-out infinite}.sk.w30{width:30%}.sk.w40{width:40%;height:18px}.sk.w70{width:70%}
@keyframes shimmer{from{background-position:150% 0}to{background-position:-50% 0}}@media (prefers-reduced-motion:reduce){.sk{animation:none}}
table.list{display:table;width:100%;border-collapse:separate;border-spacing:0;font-size:13px}table.list th{padding:0 12px 8px;color:var(--muted);font-size:11.5px;font-weight:600;text-align:left}
table.list td{padding:14px 12px;border-top:1px solid var(--rule-soft);vertical-align:middle}table.list td:last-child{text-align:right;white-space:nowrap}table.list tr:hover td{background:var(--card-2)}
@media (max-width:680px){table.list thead{display:none}table.list td{display:block;border:0;padding:6px 12px}table.list td:last-child{text-align:left}table.list tr{display:block;border-top:1px solid var(--rule-soft);padding:8px 0}}
.logo{display:inline-grid;place-items:center;flex:0 0 auto;border-radius:26%;vertical-align:middle}.logo svg,.logo img{display:block}
.ic{width:18px;height:18px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round;flex:0 0 18px}
.prov{display:flex;align-items:center;gap:12px;font-weight:600;font-size:13.5px;white-space:nowrap}.logos{display:inline-flex;gap:6px;vertical-align:middle}
.empty-state{display:grid;justify-items:center;text-align:center;gap:10px;padding:34px 16px}.empty-state .empty-state .tile .ic{width:24px;height:24px;flex-basis:24px}.empty-state h3{font-size:16px;letter-spacing:-.02em}.empty-state p{max-width:460px;color:var(--muted)}.empty-state .actions{display:flex;gap:10px;flex-wrap:wrap;justify-content:center;align-items:center;margin-top:6px}.empty-state .actions form{display:flex}.empty-state .more{margin-top:4px;font-size:13px}
.steps{display:grid}.step{display:grid;grid-template-columns:32px minmax(0,1fr);gap:14px;padding:18px 0;border-top:1px solid var(--rule-soft)}.step:first-child{border-top:0;padding-top:4px}
.num{display:grid;place-items:center;width:28px;height:28px;border-radius:50%;background:var(--accent-soft);color:var(--accent);font:600 12.5px var(--mono)}.step.done .num{background:var(--good-soft);color:var(--good)}.step.locked .num{background:var(--card-2);color:var(--faint)}
.step h3{font-size:15px;letter-spacing:-.02em;display:flex;align-items:center;gap:10px;flex-wrap:wrap}.step p{color:var(--muted);margin-top:6px;max-width:640px}.step .do{margin-top:12px;display:flex;gap:10px;flex-wrap:wrap;align-items:center}
.step.locked h3,.step.locked p{color:var(--faint)}.locked-note{display:inline-flex;align-items:center;gap:6px;color:var(--faint);font-size:12.5px;margin-top:10px}.locked-note .ic{width:15px;height:15px;flex-basis:15px}
.preview{margin-top:14px;display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px}.preview>div{padding:14px 16px;border-radius:12px;background:var(--card-2)}.preview h4{margin:0 0 8px;font-size:11px;font:600 11px var(--mono);letter-spacing:.12em;text-transform:uppercase;color:var(--faint)}
pre.snippet{margin:0;font:12.5px/1.6 var(--mono);white-space:pre;color:var(--ink);overflow-x:auto}.step pre.snippet.diff{display:block;width:fit-content;margin-top:12px;padding:10px 16px;border-radius:10px;background:var(--card-2)}pre.snippet.diff .del{color:var(--bad)}pre.snippet.diff .add{color:var(--good)}.step.locked pre.snippet.diff{opacity:.75}.kinds{display:flex;flex-wrap:wrap;align-items:center;gap:10px;margin-top:12px}.kinds .logos{gap:5px}.kinds .more{font-size:12.5px;color:var(--muted)}.empty-state .kinds{flex-basis:100%;justify-content:center;margin:0 0 6px}pre.snippet .hl{color:var(--accent);font-weight:600}.preview ol{margin:0;padding-left:18px;color:var(--muted);font-size:13px;display:grid;gap:4px}
tr.soon td{color:var(--faint)}tr.soon .logo{filter:grayscale(1);opacity:.55}
.empty-state{display:grid;justify-items:center;text-align:center;gap:10px;padding:34px 16px}.empty-state .tile{display:flex;align-items:center;justify-content:center;gap:8px;min-width:56px;padding:0 10px;height:56px;border-radius:16px;background:var(--card-2);color:var(--muted)}
.empty-state .tile .ic{width:24px;height:24px;flex-basis:24px}.empty-state h3{font-size:16px;letter-spacing:-.02em}.empty-state p{max-width:460px;color:var(--muted)}.empty-state .actions{display:flex;gap:10px;flex-wrap:wrap;justify-content:center;align-items:center;margin-top:6px}.empty-state .actions form{display:flex}.empty-state .more{margin-top:4px;font-size:13px}
.gate{position:relative;min-height:calc(100vh - 24px)}.gate-bg{padding-top:18px;filter:blur(3px);opacity:.45;pointer-events:none;user-select:none}.gate-bg .page-title{margin:2px 0 26px}.gate-bg .sk{animation:none}
.gate-front{position:absolute;inset:0;display:grid;justify-items:center;align-content:start;padding:clamp(24px,9vh,96px) 0 48px}
.gate-panel{width:min(456px,100%);display:grid;gap:16px;padding:26px 24px 20px;border:1px solid var(--rule-soft);border-radius:20px;background:var(--card);box-shadow:0 1px 2px rgba(16,20,28,.06),0 28px 70px rgba(16,20,28,.16)}
:root[data-theme=dark] .gate-panel{box-shadow:0 1px 2px rgba(0,0,0,.4),0 28px 70px rgba(0,0,0,.55)}
.gate-panel h2{font-size:22px;letter-spacing:-.035em}.gate-panel .lede{margin-top:7px;color:var(--muted);font-size:13.5px}
.gate-back{justify-self:start;font-size:13px;font-weight:550;margin-bottom:-4px}.gate-foot{padding-top:14px;border-top:1px solid var(--rule-soft);color:var(--faint);font-size:12.5px}
.gated .side .nav a:not([href*="p=settings"]){opacity:.4;pointer-events:none}.listing .side>.nav{visibility:hidden}
/* The name at the top of the sidebar is the switcher between control planes. */
.brand-menu{display:block;padding:0}.brand-menu>summary{display:flex;align-items:center;gap:8px;padding:6px 8px;border-radius:10px}.brand-menu>summary>span{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.brand-menu.has>summary:hover,.brand-menu[open]>summary{background:var(--card)}.brand-menu:not(.has)>summary{pointer-events:none}.brand-menu:not(.has) .chev{display:none}
.brand-menu>summary .mark{width:22px;height:22px;fill:currentColor;stroke:none}.brand-menu>summary img.mark{border-radius:6px;object-fit:cover}.brand-menu>summary svg.mark[hidden]{display:none}.brand-menu>summary .chev{width:16px;height:16px;color:var(--faint)}
.brand-menu .menu-pop{left:0;right:auto;min-width:248px;font-weight:500;letter-spacing:-.015em}
.menu-pop a{display:grid;gap:1px;padding:8px 11px;border-radius:8px;font-size:13.5px;color:var(--ink);text-decoration:none}.menu-pop a small{color:var(--faint);font-size:12px;font-weight:400}.menu-pop a:hover,.menu-pop a[aria-current=true]{background:var(--card-2)}.menu-pop a.space{grid-template-columns:28px minmax(0,1fr);column-gap:10px;align-items:center}.menu-pop a.space>.logo{grid-row:1/3;border-radius:7px}.menu-pop a.space>span:not(.logo),.menu-pop a.space>small{grid-column:2;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.menu-pop a.space[aria-current=true]>span:not(.logo)::after{content:"✓";float:right;color:var(--accent);font-weight:600}
img.logo{object-fit:cover;background:var(--card-2)}.dlg .limit-do{display:flex;gap:8px;justify-content:flex-end}.dlg .limit-do input:not([type=hidden]){flex:1;min-width:0;height:36px}.dlg .limit-do .button{height:36px;padding:0 16px}.secret-form{display:grid;gap:12px}.secret-form label{display:grid;gap:5px;font-size:12.5px;color:var(--muted)}.secret-form input,.secret-form textarea{height:36px;border:1px solid var(--rule);border-radius:8px;background:var(--card);color:var(--ink);padding:0 10px;font:inherit;font-size:13px}.secret-form textarea{height:auto;padding:8px 10px;resize:vertical;font-family:var(--mono,ui-monospace,monospace)}.secret-form details{display:grid;gap:10px}.secret-form details[open]>summary{margin-bottom:10px}.secret-form details label+label{margin-top:10px}.secret-form summary{cursor:pointer;font-size:12.5px;color:var(--muted)}.secret-form .button{justify-self:end;height:36px;padding:0 16px}
.acct{border:1px solid var(--rule);border-radius:14px;background:var(--card)}.acct-do{display:flex;align-items:center;gap:10px}.acct-head{display:grid;grid-template-columns:36px minmax(0,1fr) auto;gap:14px;align-items:center;padding:14px 16px 14px 14px}.acct-head strong{display:block;font-size:14.5px;font-weight:600;letter-spacing:-.02em}.acct-head small{display:block;margin-top:2px;color:var(--muted);font-size:12.5px;line-height:1.45}
.acct-facts{margin:0;border-top:1px solid var(--rule-soft)}.acct-facts>div{display:grid;grid-template-columns:170px minmax(0,1fr) auto;gap:16px;align-items:center;padding:12px 16px;border-top:1px solid var(--rule-soft)}.acct-facts>div:first-child{border-top:0}.acct-facts dt{color:var(--muted);font-size:13px}.acct-facts dd{margin:0;font-size:13.5px;font-weight:500}.acct-facts dd small{display:block;margin-top:2px;color:var(--muted);font-size:12.5px;font-weight:400;line-height:1.45}
.acct-regions{list-style:none;margin:0;padding:0;display:grid;gap:8px}.acct-regions li{display:grid;grid-template-columns:150px minmax(0,1fr) auto auto;gap:12px;align-items:center;min-height:30px}.acct-facts dd:has(.acct-regions){grid-column:2/-1}.acct-facts dd small a{color:inherit;text-decoration:underline}.acct-regions .ar-name small{display:inline;margin:0 0 0 6px}.acct-regions .ar-use{color:var(--muted);font-weight:400}.acct-regions .ar-cpu{color:var(--muted);font-weight:400;font-variant-numeric:tabular-nums;white-space:nowrap}
@media (max-width:680px){.acct-head{grid-template-columns:36px minmax(0,1fr)}.acct-do{grid-column:2;flex-wrap:wrap}.acct-facts>div{grid-template-columns:1fr;gap:4px}.acct-facts dd:has(.acct-regions){grid-column:auto}.acct-regions li{grid-template-columns:1fr auto;gap:2px 12px}.acct-regions .ar-use{grid-column:1/-1;grid-row:2}}
.logo.initial{background:var(--card-2);color:var(--muted);font-weight:600;letter-spacing:0;line-height:1}.menu-pop a.space[aria-current=true]>.logo.initial,.menu-pop a.space:hover>.logo.initial{background:var(--card)}
.spaces{display:grid;place-items:center;min-height:100vh;padding:24px}.spaces>div{display:grid;gap:14px;width:min(460px,100%)}.spaces .mark{width:30px;height:30px}.spaces h1{font-size:26px;letter-spacing:-.035em;margin-top:6px}.spaces p{color:var(--muted);font-size:14.5px;line-height:1.5;margin-bottom:6px}.spaces .picks{display:grid;gap:8px}.spaces .button{justify-self:start;margin-top:6px}
.spaces .picks-do{display:flex;gap:8px;flex-wrap:wrap}.menu-pop hr{width:100%;border:0;border-top:1px solid var(--rule-soft);margin:4px 0}
.side-foot{display:grid;gap:12px;margin-top:auto;padding-top:20px}.side-foot .nav{margin-top:0}#side-update:empty{display:none}
.side-update{display:grid;gap:6px;padding:12px;border:1px solid var(--rule-soft);border-radius:12px;background:var(--card);box-shadow:var(--shadow)}
.side-update strong{display:flex;align-items:center;gap:8px;font-size:12.5px;letter-spacing:-.01em}.side-update small{color:var(--muted);font-size:11.5px;line-height:1.45}
.side-update small a{color:var(--accent);font-weight:550}.side-update form{margin-top:4px}
.release{display:grid;gap:8px;padding:4px 0}.release+.release{padding-top:14px;border-top:1px solid var(--rule-soft)}.release-head{display:flex;align-items:center;gap:10px;flex-wrap:wrap}.release-head strong{font-size:14px}
.release ul{margin:0;padding-left:18px;display:grid;gap:5px;color:var(--ink);font-size:13px;line-height:1.5}.release li::marker{color:var(--faint)}.release code{font:12px var(--mono)}.side-update .button{width:100%;justify-content:center}.side-update .button:disabled{opacity:.7;cursor:progress}
.picks{display:grid;gap:8px}
.pick{display:grid;grid-template-columns:36px minmax(0,1fr) auto;align-items:center;gap:14px;padding:12px 14px;border:1px solid var(--rule);border-radius:14px;background-color:var(--card);color:var(--ink);transition:border-color .15s,box-shadow .15s,transform .18s cubic-bezier(.2,.7,.3,1)}
a.pick:hover,summary.pick:hover{border-color:var(--faint);box-shadow:0 1px 2px rgba(16,20,28,.05),0 10px 24px rgba(16,20,28,.08);transform:translateY(-1px)}
.pick strong{display:flex;align-items:center;gap:8px;font-size:14.5px;font-weight:600;letter-spacing:-.02em}.pick small{display:block;margin-top:2px;color:var(--muted);font-size:12.5px;line-height:1.35}
.pick-end{display:flex;align-items:center}.pick-end .ic{width:16px;height:16px;flex-basis:16px;stroke:var(--faint);transition:transform .2s}
.pick .last{padding:2px 8px;border:1px solid var(--accent);border-radius:999px;color:var(--accent);font-size:11px;font-weight:600;letter-spacing:0;white-space:nowrap}
.pick.last-used{border-color:var(--accent);background-color:var(--pick-last)}.pick.last-used .pick-end .ic{stroke:var(--accent)}
details.more summary{list-style:none;cursor:pointer}details.more summary::-webkit-details-marker{display:none}details.more[open] summary{margin-bottom:8px}details.more[open] .chev{transform:rotate(180deg)}
.stack{display:grid;grid-template-columns:repeat(2,16px);gap:3px;place-content:center;width:36px;height:36px;border-radius:10px;background:var(--card-2)}.stack .logo{border-radius:4px}
.pick.soon{border-style:dashed;background-color:transparent}.pick.soon strong{color:var(--muted)}.pick.soon small{color:var(--faint)}.pick.soon .logo{filter:grayscale(.6);opacity:.7}
.soon-tag{padding:2px 9px;border:1px solid var(--rule);border-radius:999px;color:var(--faint);font-size:11px;font-weight:600}
.button.sm{height:32px;padding:0 12px;font-size:12.5px}.pick-end form{display:flex;gap:8px;align-items:center}.pick-end select{height:32px;padding:0 8px;font-size:12.5px}.pick-end{gap:8px}.picks.page{max-width:760px}.picks.page.wide{max-width:none}a.addr{color:var(--muted);text-decoration:none}a.addr:hover{color:var(--ink);text-decoration:underline}
.first{display:flex;align-items:center;justify-content:space-between;gap:16px;padding:16px 2px 2px;border-top:1px solid var(--rule-soft)}.first strong{display:block;font-size:14px;font-weight:600;letter-spacing:-.02em}.first small{display:block;margin-top:2px;color:var(--muted);font-size:12.5px;line-height:1.4}
.then{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:18px;padding:18px 0 4px;border-top:1px solid var(--rule-soft)}.then-step{display:grid;grid-template-columns:28px minmax(0,1fr);gap:12px;align-items:start}
.then-step .num{background:var(--card-2);color:var(--faint)}.then-step h3{font-size:14px;letter-spacing:-.02em;line-height:1.3;color:var(--muted)}.then-step p{margin-top:3px;color:var(--faint);font-size:13px}
.deploy-opt-head{display:flex;align-items:center;gap:12px}.deploy-opt-head>span:last-child{display:grid;min-width:0}.deploy-opt-head strong{font-size:15px;font-weight:600;letter-spacing:-.02em}
.deploy-opt-head small{color:var(--muted);font-size:12.5px;overflow-wrap:anywhere}.deploy-opt .eyebrow{margin:0 0 8px}.deploy-opt .adds{font-size:13.5px}
.deploy{max-width:760px;gap:20px}.deploy-head{display:flex;gap:16px;align-items:center}.deploy-head h2{font-size:19px;letter-spacing:-.03em}.deploy-head .note{margin-top:4px;overflow-wrap:anywhere}.deploy.stopped .deploy-head h2{color:var(--bad)}
.kpi.is-empty .kpi-num{color:var(--faint)}.swap{display:flex;align-items:center;gap:16px;max-width:460px;margin-top:12px;padding:12px 12px 12px 16px;border-radius:10px;background:var(--card-2)}.swap pre{flex:1;min-width:0}.logo.own-server{display:grid;place-items:center;background:var(--card-2);color:var(--ink)}.logo.own-server .ph,.logo.own-server svg{width:58%;height:58%}.server-steps{display:grid;gap:26px;max-width:640px;margin-top:22px}.server-steps>*,.server-leave>*{min-width:0}.server-steps h2{font-size:15px;font-weight:580}.server-steps .note{margin-top:4px}.server-steps .secret-form{margin-top:14px}.server-steps .secret-form .button{justify-self:start}.server-steps .swap,.server-leave .swap{max-width:none}.server-steps>section>.button{margin-top:12px}.server-leave{display:grid;gap:10px;max-width:640px;margin-bottom:16px}.server-leave .swap{margin:0}.swap .del{color:var(--faint);text-decoration:line-through}.swap .add{color:var(--good)}@media (max-width:560px){.swap{flex-direction:column;align-items:flex-start;gap:10px;padding:12px 14px}.swap pre{max-width:100%}}
.eyebrow{margin:3px 0 9px;font:600 10.5px/1 var(--mono);letter-spacing:.14em;text-transform:uppercase;color:var(--faint)}
.adds{list-style:none;margin:0;padding:0;display:grid;gap:6px}.adds li::before{content:"+";display:inline-block;width:16px;color:var(--good);font-weight:700}
.radios{display:flex;flex-wrap:wrap;gap:6px}.radios label{position:relative;display:inline-flex}.radios input{position:absolute;opacity:0;pointer-events:none}
.radios span{display:inline-flex;align-items:center;height:32px;padding:0 12px;border:1px solid var(--rule);border-radius:9px;background:var(--card);cursor:pointer}.radios input:checked+span{border-color:var(--accent);background:var(--accent-soft)}.radios input:focus-visible+span{outline:2px solid var(--accent);outline-offset:2px}
.deploy-do{display:flex;align-items:center;gap:14px;flex-wrap:wrap}.step .deploy-alt{margin-top:14px;font-size:13px}
.progress{list-style:none;margin:0;padding:18px 0 0;border-top:1px solid var(--rule-soft);display:grid;gap:13px}.progress li{display:flex;align-items:center;gap:12px;color:var(--faint);font-size:13.5px}.progress li.done,.progress li.now,.progress li.failed{color:var(--ink)}
.tick{display:grid;place-items:center;flex:0 0 22px;width:22px;height:22px;border:1.5px solid var(--rule);border-radius:50%;font-size:12px;font-weight:700}.tick .ic{width:13px;height:13px;flex-basis:13px}
.progress li.done .tick{border:0;background:var(--good-soft);color:var(--good)}.progress li.now .tick{border:2px solid var(--rule);border-top-color:var(--accent);animation:spin .8s linear infinite}.progress li.failed .tick{border:0;background:var(--bad-soft);color:var(--bad)}

[data-refresh]{display:none}
.figures .sk{display:block}.sk.fig{display:block;width:56%;height:34px;margin:0 0 10px;border-radius:9px}.sk.thin{height:10px;margin:6px 0 0}.sk.pillish{width:64px;height:22px;margin:0;border-radius:999px}
.row.sk-row .sk{display:block}.row.sk-row .sk.w40{margin:2px 0 0}.row.sk-row:hover{background:none}
.loading-note{display:inline-flex;align-items:center;gap:8px;color:var(--faint);font-size:12.5px;opacity:0;animation:appear .3s ease 3s forwards}@keyframes appear{to{opacity:1}}
.waiting-for{display:inline-flex;align-items:center;gap:8px;color:var(--muted);font-size:13px}.waiting-for .mini-spin{flex:0 0 auto}
.mini-spin{flex:0 0 auto;box-sizing:border-box;width:12px;height:12px;border:2px solid var(--rule);border-top-color:var(--accent);border-radius:50%;animation:spin .8s linear infinite}
@media (prefers-reduced-motion:reduce){.mini-spin{animation:none}.loading-note{animation:none;opacity:1}}@media (prefers-reduced-motion:reduce){.progress li.now .tick{animation:none;border-top-color:var(--rule)}}
@media (max-width:760px){.then{grid-template-columns:minmax(0,1fr);gap:12px}}
@media (max-width:560px){.gate-panel{padding:22px 18px 18px}.first{flex-direction:column;align-items:stretch}.pick.act{grid-template-columns:36px minmax(0,1fr)}.pick.act .pick-end{grid-column:2;flex-wrap:wrap}}
details summary{cursor:pointer;color:var(--muted);font-size:12.5px}details[open] summary{margin-bottom:10px}
table{border-collapse:collapse;font-size:12.5px}td{padding:4px 12px 4px 0}
/* Runners: the places in order, the default machine, labels. */
input[type=number]{height:32px;width:78px;padding:0 8px;border:1px solid var(--rule);border-radius:9px;background:var(--card);color:var(--ink);font-variant-numeric:tabular-nums}
.waiting{display:flex;flex-wrap:wrap;align-items:center;gap:8px;padding:10px 12px;border-radius:10px;background:var(--open-soft);color:var(--open-ink);font-size:12.5px}.waiting .pill{background:var(--card)}
.check{display:flex;align-items:center;gap:8px;height:36px;font-size:12.5px;color:var(--ink)}.check input{width:16px;height:16px;accent-color:var(--accent)}
.note.warn{color:var(--open-ink)}
.field{display:grid;gap:6px;font-size:12px;color:var(--muted);font-weight:500}.field-more{font-size:12px}.field-more summary{cursor:pointer;color:var(--muted);font-weight:500;margin-bottom:6px}.field-more textarea{width:100%;box-sizing:border-box;font:12px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;padding:8px 10px;border:1px solid var(--rule);border-radius:10px;background:var(--card);color:var(--ink);resize:vertical}.field select{min-width:110px}.field small{font-weight:400;font-size:11.5px;color:var(--faint);line-height:1.45}
/* Runner providers: compact rows, dragged into order; each with a settings dialog. */
.pools{list-style:none;margin:0;padding:0;display:grid;border:1px solid var(--rule-soft);border-radius:12px;overflow:hidden}
.pool{display:grid;grid-template-columns:16px 32px minmax(0,1fr) auto 32px;gap:12px;align-items:center;padding:10px 10px 10px 8px;background:var(--card);cursor:grab}.pool+.pool{border-top:1px solid var(--rule-soft)}
.pool:hover .grip{color:var(--muted)}.pool.dragging{opacity:.55;background:var(--card-2)}.order-note{margin-left:auto;display:inline-flex;align-items:center;gap:7px;font-size:12.5px;color:var(--muted)}.order-note.saved{color:var(--good)}.order-note.bad{color:var(--bad)}.order-note svg{width:15px;height:15px;fill:none;stroke:currentColor;stroke-width:2.4;stroke-linecap:round;stroke-linejoin:round}.pool{transition:box-shadow .3s}
.section-title{font-size:14px;font-weight:600;letter-spacing:-.01em;margin:28px 0 12px}
.num-unit{display:flex;align-items:center;gap:8px}.num-unit input{width:120px;height:34px}.sub-h{margin:18px 0 4px;font-size:13.5px;letter-spacing:-.01em}.qsec.flat .limit-do{display:flex;align-items:center;gap:10px}.prov-list{display:grid;gap:12px}.prov-card.still{cursor:default}.prov-card.still:hover{transform:none;box-shadow:none;border-color:var(--rule-soft)}.prov-end form{display:contents}button.pick{width:100%;text-align:left;font:inherit;cursor:pointer}
.prov-card{display:grid;gap:14px;padding:18px 20px;border:1px solid var(--rule-soft);border-radius:16px;background:var(--card);color:var(--ink);text-decoration:none;transition:border-color .15s,transform .15s,box-shadow .15s}.prov-card:hover{border-color:var(--rule);transform:translateY(-1px);box-shadow:0 10px 28px rgba(0,0,0,.14)}.prov-card.still:hover{transform:none;box-shadow:none}
.prov-top{display:grid;grid-template-columns:auto minmax(0,1fr) auto;gap:14px;align-items:center}.prov-main{display:grid;gap:3px;min-width:0}.prov-main strong{font-size:15px;letter-spacing:-.015em}.prov-main small{color:var(--muted);font-size:12.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.prov-end{display:flex;align-items:center;gap:8px}.chev-r{width:18px;height:18px;fill:none;stroke:var(--faint);stroke-width:2;stroke-linecap:round;stroke-linejoin:round}.prov-card:hover .chev-r{stroke:var(--ink)}
.rchips{display:flex;flex-wrap:wrap;gap:6px;padding-left:54px}.rchip{display:inline-flex;align-items:center;gap:7px;height:26px;padding:0 11px;border-radius:999px;background:var(--card-2);font-size:12px;color:var(--ink)}.rchip i{width:6px;height:6px;border-radius:50%;background:var(--good)}.rchip.off{color:var(--muted)}.rchip.off i{background:var(--faint)}
.prov-hero{margin-bottom:16px}.prov-title{font-size:20px!important}.prov-hero .prov-end .button svg{width:15px;height:15px;fill:none;stroke:currentColor;stroke-width:1.8}
.prov-plane{display:flex;align-items:center;gap:10px;margin-top:16px;padding:10px 12px;border-radius:12px;background:var(--card-2);font-size:12.5px;color:var(--muted)}.prov-plane span:nth-child(2){flex:1}
.fold-top{display:flex;flex-wrap:wrap;align-items:center;gap:8px 12px;margin:-4px 0 12px;font-size:12.5px;color:var(--muted)}.fold-top>span:first-child{flex:1 1 220px}
.qsec.flat{display:flex;align-items:center;gap:12px;padding:11px 14px;background:var(--card);font-size:13px}.qsec.flat .qsec-main{flex:1}.qsec-val{color:var(--ink);font-size:13px}
.qsec-body .acct-regions{margin:0}.bar .button.primary svg{width:15px;height:15px;fill:none;stroke:currentColor;stroke-width:2.2;stroke-linecap:round}
.route-list{counter-reset:route;overflow:visible}.route-list>li:first-child{border-top-left-radius:11px;border-top-right-radius:11px}.route-list>li:last-child{border-bottom-left-radius:11px;border-bottom-right-radius:11px}.route-list .menu[open]{z-index:30}.pool.route{grid-template-columns:22px 16px 28px minmax(0,1fr) auto 32px;padding:8px 8px 8px 12px;gap:10px}.pool.route::before{counter-increment:route;content:counter(route);display:grid;place-items:center;width:22px;height:22px;border-radius:50%;background:var(--card-2);color:var(--muted);font-size:11.5px;font-weight:600}.pool.route .logo{width:28px!important;height:28px!important}.pool.route .grip{opacity:0;transition:opacity .15s}.pool.route:hover .grip{opacity:1}.pool.route .row-do .icon-btn{opacity:.45}.pool.route:hover .row-do .icon-btn{opacity:1}.pool.route .pool-main strong{font-size:13px}
.q-head{display:flex;align-items:center;gap:10px;color:var(--ink);text-decoration:none;margin-right:auto}.q-head h2{margin:0}.q-head:hover .chev-r{stroke:var(--ink)}
.q-note{display:flex;flex-wrap:wrap;align-items:center;gap:8px 14px;margin:2px 0 14px;font-size:12.5px;color:var(--muted)}.q-label{display:inline-flex;align-items:center;gap:0;border:1px solid var(--rule-soft);border-radius:8px;overflow:hidden;background:var(--card-2)}.q-label code{padding:4px 10px;font-size:12px;color:var(--ink);background:none}.q-copy{border:0;border-left:1px solid var(--rule-soft);background:none;color:var(--muted);font:inherit;font-size:11.5px;padding:4px 10px;cursor:pointer}.q-copy:hover{color:var(--ink)}.q-route{flex:1 1 100%;display:flex;align-items:center;gap:14px;padding:12px 14px;border:1px solid var(--rule-soft);border-radius:12px;background:var(--accent-soft)}.q-route-icon{flex:none;display:grid;place-items:center;width:34px;height:34px;border-radius:9px;background:var(--card);color:var(--accent)}.q-route-icon svg{width:19px;height:19px;fill:none;stroke:currentColor;stroke-width:1.6;stroke-linecap:round;stroke-linejoin:round}.q-route-main{flex:1;display:flex;flex-direction:column;gap:2px;min-width:0}.q-route-main strong{font-size:13.5px;color:var(--ink);font-weight:600}.q-route-main small{font-size:12.5px;color:var(--muted)}.q-route-main code{font-size:12px}.q-route .button{flex:none}.q-route.had{background:none}.q-sub .q-route{margin-top:2px}
@media (max-width:680px){.pool.route{grid-template-columns:22px 28px minmax(0,1fr) 32px}.pool.route .grip{display:none}.pool.route .pool-now{grid-column:3;grid-row:2;justify-content:flex-start}}
.q-title{display:flex;align-items:center;gap:8px}.q-title .icon-btn{margin:0}.pool.still-route{cursor:default;grid-template-columns:22px 28px minmax(0,1fr)}.prov-hero .logo svg{width:22px;height:22px;fill:none;stroke:currentColor;stroke-width:1.8}
.pool.step{display:block;padding:12px 14px;cursor:grab}.step-top{display:grid;grid-template-columns:16px 22px 28px minmax(0,1fr) auto 28px;gap:10px;align-items:center}.step-top{grid-template-columns:16px 22px 28px minmax(0,1fr) 32px}.pool.step .grip{color:var(--muted)}.step-menu .menu-pop{left:auto;right:0;min-width:270px}.menu-note{display:block;padding:7px 11px 5px;color:var(--faint);font-size:12px}.step-menu .row-do{display:block}
.route-list .pool.step{counter-increment:route}.step-num::before{content:counter(route);display:grid;place-items:center;width:22px;height:22px;border-radius:50%;background:var(--card-2);color:var(--muted);font-size:11.5px;font-weight:600}
.pool.step.still{cursor:default}.pool.step.still .step-top{grid-template-columns:28px minmax(0,1fr) 32px}.pool.step.still .step-top.ends{grid-template-columns:28px minmax(0,1fr) auto}pre.mono{white-space:pre-wrap;overflow-wrap:anywhere;line-height:1.6}.step-do{flex-wrap:wrap;justify-content:flex-end}@media (max-width:680px){.pool.step.still .step-top.ends{grid-template-columns:28px minmax(0,1fr)}.pool.step.still .step-top.ends .step-do{grid-column:2;justify-content:flex-start;margin-top:8px}}.step-do{display:flex;gap:8px;align-items:center}.q-bar>.logo{margin-right:6px}.step-main{display:grid;gap:2px;min-width:0}.step-main>span{display:flex;align-items:center;gap:8px}.step-main strong{font-size:13.5px}.step-main small{color:var(--muted);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.step-main .pill{height:20px;font-size:11px;padding:0 8px}
.cap{display:inline-flex;align-items:center;gap:4px;height:28px;padding:0 10px;border:1px solid var(--rule);border-radius:8px;background:var(--card);color:var(--ink);font:inherit;font-size:12px;white-space:nowrap}button.cap{cursor:pointer}.cap .pill{height:18px;font-size:10.5px;padding:0 7px;margin-left:2px}button.cap:hover{border-color:var(--faint)}.cap svg{width:14px;height:14px;fill:none;stroke:currentColor;stroke-width:2}
.step-bar{height:5px;margin:10px 0 0 76px;border-radius:3px;background:var(--card-2);overflow:hidden;max-width:420px}.step-bar i{display:block;height:100%;background:var(--accent)}.step-bar.near i{background:var(--open)}
.step-sub{display:block;margin:6px 0 0 76px;color:var(--faint);font-size:11.5px}.step-then{display:flex;align-items:center;gap:8px;margin:12px -14px 0;padding:7px 14px 7px 44px;border-top:1px solid var(--rule-soft);background:color-mix(in srgb,var(--card-2) 60%,transparent);color:var(--muted);font-size:12px}.step-then span{width:1px;height:12px;background:var(--rule)}.pool.step:last-child .step-then{display:none}.pool.step:last-child{padding-bottom:12px}
.pool.step .row-do .icon-btn{opacity:.45}.pool.step:hover .row-do .icon-btn{opacity:1}
@media (max-width:680px){.step-top{grid-template-columns:22px 28px minmax(0,1fr) 28px}.step-top .grip{display:none}.step-top .cap{grid-column:2/4;grid-row:2;justify-self:start}.step-bar,.step-sub{margin-left:0}}
.copy-pick{display:flex;gap:8px;align-items:center}.copy-pick select{height:32px;min-width:140px}
.pool-add{display:inline-flex;width:auto;justify-self:start;align-self:start;align-items:center;gap:6px;margin-top:12px;height:32px;padding:0 12px 0 9px;border:1px solid var(--rule);border-radius:8px;background:var(--card-2);color:var(--ink);font:inherit;font-size:13px;font-weight:500;cursor:pointer;transition:border-color .15s,background .15s}.pool-add:hover{border-color:var(--faint)}
.add-plus,.add-new{display:grid;place-items:center;width:28px;height:28px;border-radius:50%;background:var(--accent-soft);color:var(--accent);flex:none}.add-plus svg,.add-new svg{width:15px;height:15px;fill:none;stroke:currentColor;stroke-width:2.2;stroke-linecap:round}.pool-add .add-plus{width:auto;height:auto;background:none;color:var(--muted)}.pool-add .add-plus svg{width:15px;height:15px}
.add-grid{display:grid;grid-template-columns:1fr;gap:8px}.mtable{width:100%;border-collapse:collapse;font-size:13px}.mtable th{text-align:left;font-weight:500;color:var(--muted);padding:6px 8px 6px 0}.mtable td{padding:6px 8px 6px 0;border-top:1px solid var(--rule-soft)}.mtable .mprice{text-align:right;white-space:nowrap}
/* On a phone each machine takes two lines: its label, then its size and system with the figures at the end. */
@media (max-width:640px){.mtable,.mtable tbody{display:block}.mtable tr{display:flex;flex-wrap:wrap;align-items:end;row-gap:3px;padding:9px 0;border-top:1px solid var(--rule-soft);font-size:12px;line-height:1.35}.mtable tr:first-child{border-top:0;padding-top:0;font-size:11px}.mtable th,.mtable td{padding:0;border:0}.mtable th:first-child{display:none}.mtable td:first-child{flex:1 0 100%}.mtable :is(th,td):nth-child(3){flex:1;white-space:nowrap}.mtable :is(th,td):nth-child(3)::before{content:"·";margin:0 .3em}.mtable :is(th,td):nth-child(4){width:60px}.mtable :is(th,td).mprice{width:auto;min-width:52px}.mtable th.mprice{width:52px;white-space:normal}}
.spend-pick{display:grid;gap:8px;justify-items:start}.spend-pick .check{display:inline-flex;align-items:center;gap:8px}.spend-pick .money input{width:80px}.add-grid form{display:contents}.add-group{margin:10px 2px 0;font-size:12px;color:var(--muted)}
.add-tile{display:grid;grid-template-columns:36px minmax(0,1fr) 28px;gap:12px;align-items:center;width:100%;min-height:68px;padding:12px;border:1px solid var(--rule);border-radius:14px;background:var(--card);color:var(--ink);font:inherit;text-align:left;text-decoration:none;cursor:pointer;transition:border-color .15s,transform .15s,box-shadow .15s}.add-tile:hover{border-color:var(--accent);transform:translateY(-1px);box-shadow:0 8px 20px rgba(0,0,0,.12)}.add-tile:hover .add-plus{background:var(--accent);color:#fff}
.add-main{display:grid;gap:2px;min-width:0}.add-main strong{font-size:13.5px;letter-spacing:-.01em}.add-main small{color:var(--muted);font-size:12px;line-height:1.35;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.add-tile.new{grid-template-columns:36px minmax(0,1fr);border-style:dashed;background:none}.add-tile.new .add-new{width:36px;height:36px}
.qsecs{display:grid;border:1px solid var(--rule-soft);border-radius:12px;overflow:hidden}.qsec+.qsec{border-top:1px solid var(--rule-soft)}.qsec>summary{display:flex;align-items:center;gap:12px;padding:11px 14px;list-style:none;cursor:pointer;background:var(--card);color:var(--ink);font-size:13px;margin:0}.qsec>summary::-webkit-details-marker{display:none}.qsec>summary:hover{background:var(--card-2)}.qsec[open]>summary{margin:0;background:var(--card-2)}.qsec[open] .qsec-open{display:none}
.qsec-main{display:grid;gap:2px;min-width:0;flex:1}.qsec-main strong{font-size:13.5px;letter-spacing:-.015em}.qsec-main small{color:var(--muted);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}@media (max-width:640px){.qsec-main small{white-space:normal}}.qsec-open{color:var(--accent);font-size:12.5px;font-weight:500}.qsec-body{display:grid;gap:14px;padding:14px;border-top:1px solid var(--rule-soft)}.qsec-body>.pill{justify-self:start}.qsec-foot{display:flex;gap:8px;justify-content:flex-end}
.seg-any{display:flex;gap:14px;font-size:12.5px;color:var(--ink);font-weight:400}.seg-any label{display:inline-flex;align-items:center;gap:6px}.chips-in{display:flex;flex-wrap:wrap;gap:6px;align-items:center;min-height:36px;padding:4px 6px;border:1px solid var(--rule);border-radius:10px;background:var(--card)}.chips-in[hidden],.checks[hidden]{display:none}.chip-x{display:inline-flex;align-items:center;gap:4px;height:24px;padding:0 4px 0 9px;border-radius:999px;background:var(--card-2);color:var(--ink);font:12px var(--mono,ui-monospace,monospace)}.chip-x button{border:0;background:none;color:var(--muted);cursor:pointer;font-size:14px;line-height:1;padding:0 4px}.chip-x button:hover{color:var(--bad)}.chips-in input.chip-add{flex:1;min-width:160px;height:26px;padding:0 4px;border:0;border-radius:0;outline:0;background:none;color:var(--ink);font:inherit;font-size:12.5px}
.checks{display:flex;flex-wrap:wrap;gap:0 16px}.checks .check{height:30px}.seen-in{margin:0;padding-left:18px;font-size:12.5px;color:var(--ink)}.bar .icon-btn{margin-right:auto;margin-left:-6px}
.pool.in-queue{grid-template-columns:16px 32px minmax(0,1fr) auto 32px 32px}.row-do{display:contents}details.add-runner{margin-top:10px}details.add-runner>summary{display:inline-flex;list-style:none;font-weight:500;color:var(--accent)}details.add-runner>summary::-webkit-details-marker{display:none}details.add-runner .note{margin-top:8px}
.pool.still{cursor:default;grid-template-columns:32px minmax(0,1fr) auto 32px;padding-left:12px}.pool.still.bare{grid-template-columns:minmax(0,1fr);grid-auto-columns:auto;grid-auto-flow:column}.pool.moved{box-shadow:inset 3px 0 0 var(--accent)}
.grip{display:grid;place-items:center;color:var(--faint)}.grip svg{width:16px;height:16px;fill:currentColor}
.pool-main{display:grid;gap:2px;min-width:0}.pool-main strong{font-size:13.5px;letter-spacing:-.015em}.pool-main small{color:var(--muted);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.tag{margin-left:6px;padding:1px 6px;border-radius:6px;background:var(--card-2);color:var(--muted);font:500 10.5px/1.5 var(--mono);vertical-align:1px}
.pool-now{display:flex;align-items:center;gap:8px;flex-wrap:wrap;justify-content:flex-end}.pool-now .pill{height:22px;font-size:11.5px;padding:0 9px}
.lim{padding:2px 8px;border:1px solid var(--rule);border-radius:999px;color:var(--muted);font-size:11.5px;white-space:nowrap;font-variant-numeric:tabular-nums}
.icon-btn{display:grid;place-items:center;width:32px;height:32px;border-radius:9px;color:var(--muted);cursor:pointer}.icon-btn:hover{background:var(--card-2);color:var(--ink)}
.icon-btn svg{width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;stroke-linejoin:round}
.dlg{width:min(440px,calc(100vw - 32px));padding:0;border:1px solid var(--rule-soft);border-radius:16px;background:var(--card);color:var(--ink);box-shadow:0 24px 60px rgba(16,20,28,.25)}.dlg::backdrop{background:rgba(16,20,28,.35)}
.dlg-body{display:grid;gap:16px;padding:20px}.dlg-head{display:grid;grid-template-columns:36px minmax(0,1fr) 32px;gap:12px;align-items:center}.dlg-head.bare{grid-template-columns:minmax(0,1fr) 32px}.dlg-head span{display:grid;gap:2px;min-width:0}.dlg-head strong{font-size:15px}.dlg-head small{color:var(--muted);font-size:12px}
.dlg input[type=number]{width:140px;height:36px}.money{display:flex;align-items:center;gap:6px;color:var(--ink);font-size:13px}.dlg-foot{display:flex;justify-content:flex-end;gap:8px}
.dlg-danger{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:14px 20px;border-top:1px solid var(--rule-soft);background:var(--card-2)}.dlg-danger span{display:grid;gap:2px}.dlg-danger strong{font-size:13px}.dlg-danger small{color:var(--muted);font-size:11.5px}
/* supercov's prompt dialog (Workflows → Switch workflows), as it is there. */
dialog.report-modal{margin:auto;color:var(--ink)}
dialog.prompt-modal::backdrop{background:#000a;-webkit-backdrop-filter:blur(2px);backdrop-filter:blur(2px)}
.prompt-modal .sr-only{position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap;border:0}
.head-actions{display:flex;align-items:center;gap:10px;flex-wrap:wrap;justify-content:flex-end}
.jmark{display:inline-grid;place-items:center}
.subtle-button{cursor:pointer;font-family:inherit;gap:6px}
.subtle-button { display: inline-flex; align-items: center; justify-content: center; min-height: 30px; padding: 5px 12px; border: 1px solid var(--rule); border-radius: 999px; background: var(--card); color: var(--ink); font-size: 12px; font-weight: 500; box-shadow: 0 1px 2px rgba(0,0,0,.03); }
.subtle-button:hover { color: var(--ink); background: var(--card-2); border-color: var(--faint); transform: none; }
.improve-button { gap: 6px; padding-inline: 10px; white-space: nowrap; }
.agent-marks { display: inline-flex; align-items: center; isolation: isolate; }
.agent-marks .jmark { width: 18px; height: 18px; padding: 1px; border-radius: 50%; background: var(--card); }
.agent-marks .jmark + .jmark { margin-left: -5px; }
.agent-marks svg { display: block; width: 16px; height: 16px; }
.agent-marks .agent-codex svg { fill: currentColor; }
.improve-button:hover .agent-marks .jmark { background: var(--card-2); }
.improve-prompt { max-height: 45vh; overflow-y: auto; }
.report-modal.prompt-modal{width:min(100%,462px);max-height:calc(100dvh - 44px);padding:21px 23px 19px;position:relative;overflow-y:auto;overscroll-behavior:contain;border:1px solid var(--rule);border-radius:14px;background:var(--card);box-shadow:0 12px 64px #000b;color:var(--ink);opacity:1;transition:opacity .2s ease,transform .26s cubic-bezier(.2,.78,.25,1);scrollbar-width:thin}@media (prefers-color-scheme:light){.report-modal.prompt-modal{background:#fff;box-shadow:0 10px 38px #1919231a,0 2px 6px #1919230c}dialog.prompt-modal::backdrop{background:#17171c38}}
.prompt-modal-close{appearance:none;width:28px;height:28px;padding:0;position:absolute;right:13px;top:12px;z-index:2;display:grid;place-items:center;border:1px solid var(--rule);border-radius:50%;background:var(--card-2);box-shadow:none;color:var(--ink);cursor:pointer;transition:background .18s ease,transform .18s ease}
.prompt-modal-close:hover{background:var(--select,var(--card-2));color:var(--ink)}.report-modal.prompt-modal .prompt-modal-close{border:0;border-radius:6px;background:none;box-shadow:none;color:var(--muted)}.report-modal.prompt-modal .prompt-modal-close:hover{background:var(--select,var(--card-2));color:var(--ink)}dialog.prompt-modal:focus{outline:none}
.prompt-modal-close:active{transform:scale(.94)}
.prompt-modal-close svg{width:18px;height:18px;fill:none;stroke:currentColor;stroke-width:1.7;stroke-linecap:round}
.prompt-modal-step{margin-top:24px}
.prompt-modal-step-first{margin-top:4px}
.prompt-modal-step-head{min-height:32px;padding-right:45px;display:grid;grid-template-columns:32px minmax(0,1fr);align-items:center;gap:12px}
.prompt-modal-step-head>span{width:30px;height:30px;display:grid;place-items:center;border:1px solid var(--rule);border-radius:50%;background:var(--card-2);color:var(--ink);font-size:.76rem;font-weight:520}
.prompt-modal-step-head h2{margin:0;color:var(--ink);font-size:1rem;font-weight:610;line-height:1.2;letter-spacing:-.025em}
.prompt-modal-choices{margin:12px 0 0 44px;padding:0;overflow:hidden;border:1px solid var(--rule);border-radius:12px;background:var(--card-2);box-shadow:none}
.prompt-modal-choice{appearance:none;width:100%;min-height:76px;padding:14px 16px;display:grid;grid-template-columns:18px minmax(0,1fr);align-items:center;gap:12px;border:0;background:transparent;color:inherit;text-align:left;cursor:pointer;transition:background .18s ease}
.prompt-modal-choice+.prompt-modal-choice{border-top:1px solid var(--rule)}
.prompt-modal-choice:hover{background:var(--select,var(--card-2))}
.prompt-modal-choice.is-selected{background:var(--select,var(--card-2))}
.prompt-modal-choice>input{appearance:none;width:16px;height:16px;margin:0;border:1.5px solid var(--rule);border-radius:50%;background:transparent}
.prompt-modal-choice>input:checked{background:radial-gradient(circle,var(--ink) 0 4px,transparent 4.5px)}
.prompt-modal-choice>input:focus-visible{outline:2px solid #2997ff;outline-offset:3px}
.prompt-modal-choice>span{display:grid;gap:4px}
.prompt-modal-choice strong{color:var(--ink);font-size:.91rem;font-weight:590;line-height:1.2}
.prompt-modal-choice small{color:var(--muted);font-size:.73rem;line-height:1.35}
.prompt-modal-copy-card{margin:12px 0 0 44px;padding:15px;border:1px solid var(--rule);border-radius:12px;background:var(--card-2);box-shadow:none}
.prompt-modal-preview{margin:0 0 13px;color:var(--ink);font-size:.79rem;line-height:1.46;letter-spacing:-.012em}
.prompt-modal-preview code{border:0;background:linear-gradient(100deg,#ff8a39 3%,#e84474 30%,#8366ee 56%,#168bd8 78%,#09a982);color:transparent;font:inherit;font-weight:650;-webkit-background-clip:text;background-clip:text}
.prompt-modal-copy{appearance:none;width:100%;min-height:36px;padding:0 14px;display:flex;align-items:center;justify-content:center;gap:8px;border:0;border-radius:8px;background:var(--action,var(--accent));box-shadow:none;color:#fff;font:inherit;font-size:.78rem;font-weight:620;cursor:pointer;transition:background .18s ease,transform .18s ease}
.prompt-modal-copy:hover{background:var(--action-hover,var(--action,var(--accent)))}
.prompt-modal-copy:active{transform:scale(.985)}
.prompt-modal-copy.is-copied{background:#22a868}
.prompt-modal-copy svg{width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:1.7;stroke-linecap:round;stroke-linejoin:round}
.prompt-modal-instruction{margin:10px 0 0 44px;color:var(--muted);font-size:.73rem;line-height:1.45}
.prompt-modal-agents{margin:14px 0 0 44px;display:grid;grid-template-columns:repeat(4,minmax(0,1fr));align-items:start;gap:12px}
.prompt-modal-agents>span{min-width:0;display:grid;justify-items:center;gap:7px;color:var(--muted)}
.prompt-modal-agents img{width:28px;height:28px;object-fit:contain}
.prompt-modal-agents>span:nth-child(2) img,.prompt-modal-agents>span:nth-child(3) img{filter:brightness(0)}@media (prefers-color-scheme:dark){.prompt-modal-agents>span:nth-child(2) img,.prompt-modal-agents>span:nth-child(3) img{filter:brightness(0) invert(1)}}
.prompt-modal-agents small{max-width:100%;font-size:.59rem;line-height:1.2;text-align:center;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.prompt-modal :focus-visible{outline:2px solid rgba(96,174,255,.92);outline-offset:3px}
.perm-needs{list-style:none;margin:0;padding:0;display:grid;gap:13px}
.perm-needs li{display:grid;gap:4px}
.perm-needs strong{display:flex;align-items:baseline;justify-content:space-between;gap:10px;color:var(--ink);font-size:.86rem;font-weight:590;line-height:1.25}
.perm-needs em{flex:none;padding:2px 8px;border-radius:999px;background:var(--card-2);color:var(--muted);font-size:.62rem;font-style:normal;font-weight:560}
.perm-needs small{color:var(--muted);font-size:.73rem;line-height:1.42}
.perm-needs small span{color:var(--faint)}
.perm-action{margin:12px 0 0 44px;display:grid;gap:8px}
.perm-field{margin:12px 0 0 44px;display:grid;gap:7px}
.perm-field[hidden]{display:none}
.prompt-modal .perm-field input{width:100%;box-sizing:border-box;height:36px;padding:0 11px;border:1px solid var(--rule);border-radius:8px;background:var(--card-2);box-shadow:none;color:var(--ink);font:inherit;font-size:.86rem;letter-spacing:-.01em}
.prompt-modal .perm-field input::placeholder{color:var(--faint)}
.prompt-modal .perm-field input:focus{outline:2px solid rgba(96,174,255,.92);outline-offset:1px;border-color:transparent}
.perm-field small{color:var(--muted);font-size:.7rem;line-height:1.4}
.perm-modal form{margin:0}
.perm-action form{margin:0}
a.prompt-modal-copy{box-sizing:border-box;text-decoration:none}
.prompt-modal-copy.is-quiet{background:var(--card);border:1px solid var(--rule);box-shadow:none;color:var(--ink)}
.prompt-modal-copy.is-quiet:hover{background:var(--select,var(--card-2))}
@media (max-width:520px){
.report-modal.prompt-modal{max-height:calc(100dvh - 20px);padding:17px 16px 18px;border-radius:14px}
.prompt-modal-close{right:12px;top:12px;width:28px;height:28px}
.prompt-modal-step{margin-top:21px}
.prompt-modal-step-first{margin-top:3px}
.prompt-modal-step-head{grid-template-columns:30px minmax(0,1fr);gap:10px}
.prompt-modal-step-head>span{width:28px;height:28px}
.prompt-modal-choices,.prompt-modal-copy-card,.prompt-modal-instruction,.prompt-modal-agents{margin-left:40px}
.prompt-modal-choice{min-height:70px;padding:12px 13px}
.prompt-modal-choice small{font-size:.69rem}
.prompt-modal-agents{gap:7px}
.prompt-modal-agents img{width:25px;height:25px}}
.report-modal.prompt-modal { font-size: 16px; }
.prompt-modal > .report-modal-head { margin: 0; }
.prompt-modal .report-modal-head h2, .prompt-modal .sr-only { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; }
.prompt-modal .prompt-modal-step-head h2 { font-size: 16px; }
.prompt-modal .prompt-modal-close { display: grid; flex: none; }
.prompt-modal .prompt-modal-close .jmark { display: contents; }
.prompt-modal .improve-prompt { max-height: none; overflow: visible; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; }
.prompt-modal .prompt-modal-copy-card .prompt-modal-copy { margin-top: 0; }
.prompt-copy-error { margin-top: 10px; color: #ffb16b; font-size: 12px; }
/* Its prompts are long: the preview scrolls in its card, so Copy stays in view. */
.prompt-modal .improve-prompt{max-height:min(300px,38vh);overflow-y:auto;overscroll-behavior:contain;padding-right:6px;scrollbar-width:thin}
.dlg-signin{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;margin:14px 0 2px;padding:12px 14px;border-radius:10px;background:var(--card-2)}
.button.danger,:root[data-theme=dark] .button.danger{color:var(--bad);background:var(--card);border:1px solid var(--rule)}.button.danger:hover{background:var(--bad-soft)}
input[type=number]{height:32px;padding:0 10px;border:1px solid var(--rule);border-radius:9px;background:var(--card);color:var(--ink);font-variant-numeric:tabular-nums}
/* Machines: pick one, get its label. */
.default-machine{display:grid;grid-template-columns:36px minmax(0,1fr) auto auto;gap:14px;align-items:center;padding:14px 14px 14px 12px;border:1px solid var(--rule-soft);border-radius:12px}
.dm-main{display:grid;gap:2px;min-width:0}.dm-main strong{font-size:13.5px;letter-spacing:-.015em}.dm-main small{color:var(--muted);font-size:12px}.dm-spec{display:flex;flex-wrap:wrap;gap:6px;justify-content:flex-end}
.picker-head{display:grid;gap:4px;padding-top:6px}.picker-head h3{font-size:13.5px;letter-spacing:-.01em}
.default-machine>form{display:contents}.default-machine>form>.button{grid-column:4}.default-machine>.button{grid-column:4}
@media (max-width:680px){.default-machine{grid-template-columns:36px minmax(0,1fr)}.dm-spec{grid-column:1/-1;justify-content:flex-start}.default-machine .button,.default-machine>form>.button{grid-column:1/-1;justify-self:start}}
.picks.compact .pick{padding:10px 12px}.picks.compact .logo{width:30px!important;height:30px!important}.steps .picks.compact{margin-top:10px}
details.connect{display:block}details.connect>summary{margin:0}details.connect>summary .button{pointer-events:none}details.connect[open]>summary{border-bottom-left-radius:0;border-bottom-right-radius:0}details.connect .gl-form{padding:16px 18px 18px;border:1px solid var(--rule-soft);border-top:0;border-radius:0 0 12px 12px;background:var(--card)}
.two-snippets{display:grid;grid-template-columns:repeat(auto-fit,minmax(260px,1fr));gap:12px}.snippet-head{display:flex;align-items:center;gap:8px;margin-bottom:8px;font-size:12.5px;font-weight:600}.snippet-head .logo{border-radius:5px}
/* Overview, after supercov's report: a quiet line at the top, big card titles, rings, a table to look at. */
.sep{color:var(--faint)}
.live{display:inline-flex;align-items:center;gap:6px;color:var(--good);font-weight:550}.live i{width:7px;height:7px;border-radius:50%;background:currentColor}.live.bad{color:var(--bad)}
.card.big>.card-head h2{font-size:22px;letter-spacing:-.025em}
.card-head .loading-note{margin-left:auto}
.status-line{display:flex;flex-wrap:wrap;align-items:center;gap:8px;margin-top:-6px;color:var(--muted);font-size:13.5px}
.status{display:inline-flex;align-items:center;gap:7px;font-weight:550;color:var(--muted)}.status svg{width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:2.2;stroke-linecap:round;stroke-linejoin:round}.status.good{color:var(--good)}.status.open{color:var(--open-ink)}
.metrics{display:grid;grid-template-columns:repeat(auto-fit,minmax(230px,1fr));gap:20px 28px;padding:6px 0 4px}
.tile{display:grid;align-content:start;gap:4px;min-width:0;padding-right:8px}.tile .metric-cap{margin-top:2px}.tile .metric-sub{margin-top:6px}.tile .sk{display:block}.sk.block.small{height:40px;margin:8px 0}
.axis{display:flex;justify-content:space-between;color:var(--faint);font-size:11px}
.vs{display:grid;gap:6px;margin-top:10px}.vs>div{display:grid;grid-template-columns:52px minmax(0,1fr) 62px;gap:8px;align-items:center;font-size:12px;color:var(--muted)}.vs .mono{text-align:right}
.vs-bar{display:block;height:8px;border-radius:4px;background:var(--card-2);overflow:hidden}.vs-bar i{display:block;height:100%;border-radius:4px}.vs-bar .you{background:var(--accent)}.vs-bar .them{background:var(--faint)}
.seg{display:inline-flex;padding:3px;border-radius:999px;background:var(--card-2)}.seg input{position:absolute;opacity:0;pointer-events:none}.seg label{display:inline-flex;align-items:center;gap:6px;padding:6px 12px;border-radius:999px;font-size:12.5px;font-weight:600;color:var(--muted);cursor:pointer}.seg label .logo{border-radius:4px}
.seg input:checked+label{background:var(--card);color:var(--ink);box-shadow:0 1px 2px rgba(16,20,28,.08)}.seg input:focus-visible+label{outline:2px solid var(--accent)}
.seg-links{margin-left:auto}.seg-links a{display:inline-flex;align-items:center;padding:5px 11px;border-radius:999px;font-size:12px;font-weight:600;color:var(--muted);text-decoration:none}.seg-links a:hover{color:var(--ink)}.seg-links a.on{background:var(--card);color:var(--ink);box-shadow:0 1px 2px rgba(16,20,28,.08)}
.kpis.four{grid-template-columns:repeat(4,minmax(0,1fr))}@media (max-width:1100px){.kpis.four{grid-template-columns:repeat(2,minmax(0,1fr))}}@media (max-width:560px){.kpis.four{grid-template-columns:minmax(0,1fr)}}.good-text{color:var(--good);font-weight:600}
.use-steps{list-style:none;margin:0;padding:0;display:none;gap:14px}.card:has(#use-gh:checked) .use-steps.gh,.card:has(#use-gl:checked) .use-steps.gl,.use-steps.only{display:grid}
.use-steps li{display:grid;grid-template-columns:24px minmax(0,1fr);gap:12px;align-items:start;font-size:13.5px}.use-steps li .tick{margin-top:1px}.use-steps li.done .tick{background:var(--good-fill);border-color:var(--good-fill);color:#fff}.use-steps li.done{color:var(--muted)}
.use-steps pre.snippet{margin-top:8px}.use-steps a{color:var(--accent)}
.metric{display:flex;align-items:center;gap:16px;min-width:0}.metric>div{flex:1;min-width:0}.metric-big{font-size:30px;font-weight:650;letter-spacing:-.04em;line-height:1;font-variant-numeric:tabular-nums}
.metric-cap{margin-top:5px;font-size:13px;color:var(--ink)}.metric-sub{margin-top:3px;font-size:12px;color:var(--muted)}
.ring{flex:0 0 56px;width:56px;height:56px}.ring circle{fill:none;stroke-width:6}.ring .track{stroke:var(--card-2)}.ring .on{stroke:var(--faint);stroke-linecap:round}.ring.good .on{stroke:var(--good-fill)}.ring.open .on{stroke:var(--open)}.ring.accent .on{stroke:var(--accent)}
.metric-icon{flex:0 0 56px;display:grid;place-items:center;width:56px;height:56px;border-radius:50%;background:var(--card-2);color:var(--muted)}.metric-icon svg{width:22px;height:22px;fill:none;stroke:currentColor;stroke-width:2}
.sub-block{display:grid;gap:8px;padding-top:14px;border-top:1px solid var(--rule-soft)}.sub-block h3{font-size:14px;letter-spacing:-.01em}
.jt{display:grid}.jt-head,.jt-row{display:grid;grid-template-columns:minmax(0,1.5fr) minmax(0,1fr) 56px 64px 90px 64px;gap:16px;align-items:center;padding:11px 8px}
.jt-head{padding:2px 8px 8px;color:var(--faint);font-size:12px;font-weight:550;border-bottom:1px solid var(--rule-soft)}.jt-row{color:inherit;text-decoration:none;border-bottom:1px solid var(--rule-soft)}.jt-row:last-child{border-bottom:0}.jt-row:hover{background:var(--card-2)}
.jt-job{display:grid;gap:3px;min-width:0}.jt-job strong{font-size:13.5px;font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.jt-job small{display:flex;align-items:center;gap:6px;color:var(--faint);font-size:12px;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.jt-job small .logo{border-radius:4px}.jt-job small.jt-why{display:block;color:var(--bad);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.jt-job small.jt-why.open{color:var(--open-ink)}.jt-job small.jt-why.held{color:var(--faint)}.why-do{display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin:10px 0 4px}.jt-runner.count{color:var(--muted);font-size:13px}a.tab{text-decoration:none}.vs .mono{font-family:var(--sans);font-variant-numeric:tabular-nums}.split{height:6px}
.jt-runner{display:flex;align-items:center;gap:8px;min-width:0;font-size:13px;color:var(--muted);white-space:nowrap;overflow:hidden}.jt-runner .logo{border-radius:5px}.jt-runner span{overflow:hidden;text-overflow:ellipsis}.jt-runner .jt-queue{flex:none;font-size:11px;line-height:16px;color:var(--faint);border:1px solid var(--rule);border-radius:4px;padding:0 5px}
.jt-num{text-align:right;font-size:13px;color:var(--muted);font-variant-numeric:tabular-nums;white-space:nowrap}.jt-when{text-align:right;font-size:12.5px;color:var(--faint);white-space:nowrap}.faint{color:var(--faint)}
.jt-state{display:inline-flex;align-items:center;gap:7px;font-size:13px;font-weight:550;color:var(--muted)}.jt-state i{width:7px;height:7px;border-radius:50%;background:var(--faint)}.jt-state.good{color:var(--good)}.jt-state.good i{background:var(--good-fill)}.jt-state.bad{color:var(--bad)}.jt-state.bad i{background:var(--bad-fill)}.jt-state.open{color:var(--open-ink)}.jt-state.open i{background:var(--open)}.jt-state.accent{color:var(--accent)}.jt-state.accent i{background:var(--accent)}
.issues{display:grid;gap:8px}.issue{display:grid;grid-template-columns:32px minmax(0,1fr) 16px;gap:12px;align-items:center;padding:10px 12px;border-radius:11px;background:var(--card-2);color:inherit;text-decoration:none}.issue:hover{background:var(--bg-deep)}
.issue-mark{display:grid;place-items:center;width:32px;height:32px;border-radius:9px}.issue-mark svg{width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:2;stroke-linecap:round;stroke-linejoin:round}.issue-mark.bad{background:var(--bad-soft);color:var(--bad)}.issue-mark.open{background:var(--open-soft);color:var(--open-ink)}
.issue-main{display:grid;gap:2px;min-width:0}.issue-main strong{font-size:13.5px;font-weight:600}.issue-main small{color:var(--muted);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.issue .chev{width:16px;height:16px;fill:none;stroke:var(--faint);stroke-width:2}
.split{display:flex;gap:3px;height:8px;border-radius:4px;overflow:hidden}.split i{display:block;height:100%}.split-legend{display:flex;flex-wrap:wrap;gap:8px 22px;font-size:13px}.split-item{display:inline-flex;align-items:center;gap:7px}.split-item>i{width:8px;height:8px;border-radius:2px}.split-item .faint{font-variant-numeric:tabular-nums}
.split .c0,.split-item .c0{background:var(--accent)}.split .c1,.split-item .c1{background:var(--good-fill)}.split .c2,.split-item .c2{background:var(--open)}.split .c3,.split-item .c3{background:var(--muted)}.split .c4,.split-item .c4{background:var(--faint)}
.more-link{color:var(--accent)}
@media (max-width:680px){.jt-head{display:none}.jt-row{grid-template-columns:minmax(0,1fr) auto;gap:6px 12px}.jt-runner{grid-column:1}.jt-num{display:none}.jt-state{grid-row:1;grid-column:2}.jt-when{grid-column:2;grid-row:2}}
.card-foot{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:8px;padding-top:12px;border-top:1px solid var(--rule-soft)}.more-link{font-size:13px;font-weight:550}
/* Skeletons in the shape of what comes. */
.sk.logo-sk{display:block;width:36px;height:36px;margin:0;border-radius:10px}.sk.ringish{display:block;flex:0 0 56px;width:56px;height:56px;margin:0;border-radius:50%}.sk.w60{width:60%}.sk.block{display:block;height:84px;margin:0;border-radius:10px}.sk.field-sk{display:block;width:120px;height:36px;margin:0;border-radius:10px}
.sk-pick .sk,.sk-pool .sk,.default-machine .sk,.metric .sk{display:block}.sk-pick .sk.w30,.sk-pool .sk.w30{margin:0 0 8px}.sk-pick .sk.thin,.sk-pool .sk.thin{margin:0}.sk-pick:hover{background:var(--card)}.sk-pool{cursor:default}
.gh-mark{position:relative;display:inline-flex;align-items:center;gap:6px;padding:3px 9px 3px 6px;border-radius:999px;background:var(--card-2);color:var(--muted);font-size:12.5px;font-weight:550;cursor:default;outline:none}.gh-mark .logo{border-radius:4px}.gh-mark:hover,.gh-mark:focus{color:var(--ink)}
.gh-pop{position:absolute;z-index:5;top:calc(100% + 8px);right:0;width:280px;display:none;gap:10px;padding:14px;border-radius:12px;background:var(--card);border:1px solid var(--rule);box-shadow:var(--shadow);color:var(--ink);font-weight:400;white-space:normal}.gh-mark:hover .gh-pop,.gh-mark:focus .gh-pop{display:grid}.gh-pop strong{font-size:13px}.gh-pop small{color:var(--muted);font-size:12px;line-height:1.45}
.first-jobs{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:12px 20px;padding:14px 16px;border-radius:12px;background:var(--card-2)}.first-jobs strong{font-size:14px}.first-jobs .note{margin:3px 0 0}
.status-line{display:flex;flex-wrap:wrap;align-items:center;gap:6px 8px}.status{white-space:nowrap}
.slim{display:block;height:4px;margin-top:7px;border-radius:2px;background:var(--rule-soft);overflow:hidden;max-width:320px}.slim i{display:block;height:100%;background:var(--accent);border-radius:2px;transition:width .4s}.bad-text{color:var(--bad)}
.move-what{display:grid;gap:8px;margin:4px 0 6px}.move-what>.note{font-size:12px;font-weight:600;letter-spacing:.04em;text-transform:uppercase;color:var(--faint);margin-top:6px}
ul.checks{list-style:none;margin:0;padding:0;display:grid;gap:7px}ul.checks li{display:flex;align-items:flex-start;gap:9px;font-size:13.5px}ul.checks li svg{flex:0 0 16px;width:16px;height:16px;margin-top:1px;fill:none;stroke:var(--good);stroke-width:2.4;stroke-linecap:round;stroke-linejoin:round}ul.checks.stays li{color:var(--muted)}
.stale-bar{position:sticky;top:12px;z-index:20;display:flex;align-items:center;gap:10px;margin:0 0 18px;padding:10px 14px;border:1px solid var(--rule);border-radius:12px;background:var(--card);box-shadow:var(--shadow);color:var(--muted);font-size:13px}.stale-bar strong{color:var(--ink);font-weight:600}.stale-bar code{font:500 12px var(--mono);color:var(--ink)}.stale-bar .dot{flex:0 0 auto;width:8px;height:8px;border-radius:50%;background:var(--open-ink)}.stale-bar .mini-spin{flex:0 0 auto}
body.stale #live>:not(.stale-bar){opacity:.45;filter:grayscale(.5);pointer-events:none;user-select:none;transition:opacity .3s,filter .3s}
.notice{display:flex;align-items:center;gap:10px;margin:0 0 16px;padding:11px 14px;border-radius:11px;background:var(--good-soft);color:var(--good);font-size:13.5px}.notice.warn{background:var(--open-soft);color:var(--open-ink)}.crumb{margin:0 0 10px}.crumb .chip{font-size:12px}.q-bar{gap:6px;margin-bottom:6px;justify-content:flex-start}.q-bar .pick-end{margin-left:auto}.bar.q-bar .icon-btn{margin:0}.q-bar .pill{margin-left:4px}.q-sub{display:flex;flex-wrap:wrap;align-items:center;gap:12px;margin:0 0 20px}.notice.thin{padding:6px 8px 6px 12px;font-size:12.5px;border-radius:9px;margin-bottom:12px}.notice.thin .button.sm{height:26px;padding:0 10px;font-size:12px}.step-menu>summary.icon-btn{color:var(--ink);opacity:.72}.step-menu>summary.icon-btn:hover,.step-menu[open]>summary.icon-btn{opacity:1}.notice a:not(.button){color:inherit;text-decoration:underline}.notice form{margin-left:auto;flex:none}@media (max-width:640px){.notice:has(>.button),.notice:has(>form){flex-wrap:wrap;row-gap:10px}.notice>span:first-child{flex:1 1 100%}.notice>.dot+span{flex:1 1 calc(100% - 24px)}.notice>.dot{align-self:flex-start;margin-top:.5em}.notice>form{margin-left:0}}.notice svg{width:17px;height:17px;fill:none;stroke:currentColor;stroke-width:2.4;stroke-linecap:round;stroke-linejoin:round}
.warn-mark{width:36px;height:36px;background:var(--bad-soft);color:var(--bad)}.warn-mark svg{width:19px;height:19px;fill:none;stroke:currentColor;stroke-width:2;stroke-linecap:round;stroke-linejoin:round}
.pick.current{border-color:color-mix(in srgb,var(--accent) 45%,transparent);box-shadow:0 0 0 3px var(--accent-soft)}.pick.idle strong{color:var(--muted)}
details.menu{position:relative}details.menu>summary{list-style:none;cursor:pointer}details.menu[open]>summary{margin-bottom:0}details.menu>summary::-webkit-details-marker{display:none}details.menu>summary svg{width:18px;height:18px;fill:none;stroke:currentColor}details.menu>summary.button{display:inline-flex;align-items:center;gap:4px}details.menu>summary.button svg.chev{width:14px;height:14px;stroke-width:2;margin-right:-4px}details.menu[open]>summary.button svg.chev{transform:rotate(180deg)}
.menu-pop{position:absolute;z-index:20;right:0;top:calc(100% + 6px);min-width:220px;display:grid;padding:6px;border-radius:12px;background:var(--card);border:1px solid var(--rule);box-shadow:var(--shadow)}.menu-pop button{display:block;width:100%;text-align:left;padding:9px 11px;border:0;border-radius:8px;background:none;font:inherit;font-size:13.5px;color:var(--ink);cursor:pointer}.menu-pop button:hover{background:var(--card-2)}.menu-pop button.danger-item{color:var(--bad)}.menu-pop form{display:contents}
.upd{display:grid;gap:7px;min-width:190px}.upd-step{display:flex;align-items:flex-start;gap:8px;font-size:12.5px;line-height:1.45;color:var(--muted)}.upd-step .mini-spin{margin-top:3px}.upd .slim{margin-top:0}.side-update .upd{min-width:0}.upd form{margin-top:4px}
body.busy #live{opacity:.5;transition:opacity .2s .3s}body.busy .layout.only #live{opacity:1}body.busy:has(.working)::before{display:none}body.busy::before{content:"";position:fixed;z-index:50;top:0;left:0;height:2px;width:35%;background:var(--accent);animation:busy 1.1s ease-in-out infinite}@keyframes busy{0%{left:-35%}100%{left:100%}}@media (prefers-reduced-motion:reduce){body.busy::before{animation:none;width:100%;opacity:.5}}
.step-do{margin-top:14px}.step-note{margin:8px 0 0}.dm-card .default-machine{border:0;padding:0;background:none;box-shadow:none}.kept-labels{display:grid;border-top:1px solid var(--rule-soft)}.kept-label{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:10px 0;border-bottom:1px solid var(--rule-soft);font-size:13px}.kept-label:last-child{border-bottom:0;padding-bottom:0}.kept-label small{margin-left:6px;font-size:12px}#labels .limit-do input,#name .limit-do input{flex:1;min-width:0}#labels .limit-do,#name .limit-do{display:flex;gap:8px}
.dm-card .default-machine+.default-machine{margin-top:16px;padding-top:16px;border-top:1px solid var(--rule-soft);border-radius:0}.dlg.wide{width:min(760px,calc(100vw - 32px));max-width:none}.dlg.wide .picker{display:grid;gap:14px}
.rg-list{list-style:none;margin:0;padding:0;display:grid;border:1px solid var(--rule-soft);border-radius:11px;overflow:hidden}.rg{display:grid;grid-template-columns:18px minmax(0,1fr) 32px;gap:10px;align-items:center;padding:8px 8px 8px 10px;background:var(--card);border-bottom:1px solid var(--rule-soft);cursor:grab}.rg:last-child{border-bottom:0}.rg.dragging{opacity:.55;background:var(--card-2)}.rg-main{display:grid;gap:1px;min-width:0}.rg-main strong{font-size:13.5px;font-weight:550}.rg-main small{color:var(--faint);font-size:12px}.rg-list .rg:only-child .icon-btn{visibility:hidden}.rg-add{margin-top:8px;width:100%}
.aws-add:has(.working) .change{display:none}.button.working{display:inline-flex;align-items:center;gap:8px;opacity:.85;cursor:progress}.button.working .mini-spin{border-color:rgba(255,255,255,.4);border-top-color:#fff}.button.secondary.working .mini-spin{border-color:var(--rule);border-top-color:var(--accent)}
.pick-main{display:grid;gap:2px;min-width:0}.pick-main small{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.pick-main small .slim{max-width:none}
.card-head .card-sub{font-size:12.5px;color:var(--faint);margin-right:auto;margin-left:2px}.jobs-card .card-head{justify-content:flex-start;gap:10px}.jobs-card .card-head .loading-note{margin-left:auto}
.kpis{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:22px 32px;padding:6px 0 2px}.kpi{display:grid;align-content:start;min-width:0}.kpi .sk.fig{width:90px;height:30px;margin:0 0 4px}.kpi .sk.spark-sk{height:36px;margin:12px 0 4px;border-radius:6px}
.spark{display:block;width:100%;height:36px;margin:14px 0 2px;overflow:visible}.spark .base{stroke:var(--rule);stroke-width:1}.spark .a{fill:var(--accent);opacity:.8}.spark .b{fill:var(--bad-fill);opacity:.75}.spark .hit{fill:transparent}.spark .z{fill:var(--rule)}.spark g:hover .a{opacity:1}
.jobs-card .card-head{align-items:baseline}.kpi-num{font-size:30px;font-weight:650;letter-spacing:-.04em;line-height:1.05;font-variant-numeric:tabular-nums}.kpi-cap{margin-top:4px;font-size:13.5px;color:var(--muted)}.kpi-sub{margin-top:8px;min-height:24px;display:flex;align-items:center;flex-wrap:wrap;gap:6px;font-size:12.5px;color:var(--muted)}
.list-title{font-size:15px;font-weight:600;margin:28px 0 10px}.needs{list-style:none;margin:4px 0 0;padding:0;display:grid;gap:12px}.needs li{display:grid;gap:3px}.need-what{display:flex;align-items:center;gap:8px;justify-content:space-between}.needs small{color:var(--muted);font-size:12.5px;line-height:1.45}.side-update .asks{display:block;margin-top:4px;color:var(--muted)}.asks-list{border-bottom:1px solid var(--rule-soft);padding-bottom:14px;margin-bottom:6px}.limits{display:grid;gap:14px}.limits.out{margin-top:14px;padding:12px 12px 12px 14px;border:1px dashed var(--rule-soft);border-radius:12px}
.list-filter{margin-left:auto;display:flex;gap:6px;align-items:center}.list-filter .log-search{width:300px;max-width:52vw}.log-card .card-head{flex-wrap:wrap}.log-tools{margin-left:auto;display:flex;gap:6px;align-items:center}.log-search{height:28px;width:160px;padding:0 10px;border:1px solid var(--rule-soft);border-radius:999px;background:var(--card-2);color:var(--ink);font-size:12.5px}.log-tools .chip.on{background:var(--ink);color:var(--card)}
.log-steps{margin-top:10px;border:1px solid var(--rule-soft);border-radius:12px;overflow:hidden}.lstep+.lstep{border-top:1px solid var(--rule-soft)}.lstep>summary{display:flex;align-items:center;gap:10px;padding:9px 14px;cursor:pointer;list-style:none;font-size:13px}.lstep>summary::-webkit-details-marker{display:none}.lstep>summary:hover{background:var(--card-2)}.lstep[open]>summary{background:var(--card-2)}
.lsn{flex:0 1 auto;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.lsb{flex:1;display:flex;align-items:center;gap:6px;min-width:0;overflow:hidden}
.lsb .tag{font:600 10px/1 var(--mono);letter-spacing:.06em;text-transform:uppercase;padding:3px 7px;border:1px solid var(--rule);border-radius:999px;color:var(--faint);white-space:nowrap}
.lsb .lst{color:var(--faint);font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.lstep>summary::before{content:"";flex:none;width:5px;height:5px;margin:0 3px 0 1px;border-right:1.5px solid var(--faint);border-bottom:1.5px solid var(--faint);transform:rotate(-45deg);transition:transform .12s}
.lstep[open]>summary::before{transform:rotate(45deg)}
.lstep.lchild>summary{padding-left:36px}
.lstep.lhid{display:none}
.lstep.lgroup>.lines{display:none}
.lstep.lgroup[open]>summary{margin-bottom:0}.lsm{color:var(--faint);font:12px var(--mono)}
.ls{width:15px;height:15px;flex:none;border-radius:50%;display:inline-grid;place-items:center;font-style:normal;font-size:10px;font-weight:700;color:#fff}.lstep.success .ls{background:var(--good)}.lstep.success .ls::before{content:"✓"}.lstep.failure .ls{background:var(--bad)}.lstep.failure .ls::before{content:"✕"}.lstep.skipped .ls,.lstep.cancelled .ls{background:var(--faint)}.lstep.skipped .ls::before,.lstep.cancelled .ls::before{content:"–"}.lstep.pending .ls{border:1.5px solid var(--faint)}.lstep.running .ls{border:2px solid var(--accent);border-right-color:transparent;animation:spin .8s linear infinite}
.lines{counter-reset:ln;font:12px/1.6 var(--mono);padding:6px 0 10px;background:var(--card);overflow-x:auto}.lines>.note{padding:6px 14px;margin:0}/* 200 lines each, drawn only when on screen. */
.lc{content-visibility:auto;contain-intrinsic-size:auto 3840px}
.ll{display:flex;gap:12px;padding:0 14px 0 0;white-space:pre-wrap;word-break:break-word}.ln{flex:none;width:48px;text-align:right;color:var(--faint);user-select:none}.ll-more{margin:8px 14px 2px 62px}.ll:hover{background:var(--card-2)}
.lt{display:none;flex:none;color:var(--faint);user-select:none}.log-card.times .lt{display:inline}.ll.kg .lx{font-weight:650}.ll.ke{background:color-mix(in srgb,var(--bad) 10%,transparent)}.ll.ke .lx{color:var(--bad)}.ll.kw{background:color-mix(in srgb,#d29922 12%,transparent)}.ll.kc .lx{color:var(--accent)}
.log-card.finding .ll:not(.hit){display:none}.log-card.finding .lstep.nohit{display:none}.ll.hit .lx{background:color-mix(in srgb,var(--accent) 14%,transparent)}
.ab{font-weight:700}.a30,.a90{color:#6e7781}.a31,.a91{color:#cf222e}.a32,.a92{color:#1a7f37}.a33,.a93{color:#9a6700}.a34,.a94{color:#0969da}.a35,.a95{color:#8250df}.a36,.a96{color:#1b7c83}.a37,.a97{color:var(--muted)}
:root[data-theme=dark] .a31,:root[data-theme=dark] .a91{color:#ff7b72}:root[data-theme=dark] .a32,:root[data-theme=dark] .a92{color:#3fb950}:root[data-theme=dark] .a33,:root[data-theme=dark] .a93{color:#d29922}:root[data-theme=dark] .a34,:root[data-theme=dark] .a94{color:#58a6ff}:root[data-theme=dark] .a35,:root[data-theme=dark] .a95{color:#bc8cff}:root[data-theme=dark] .a36,:root[data-theme=dark] .a96{color:#39c5cf}
pre.log{margin:0;font:12px/1.55 var(--mono);white-space:pre-wrap;word-break:break-word;color:var(--ink);background:var(--card-2);border-radius:10px;padding:12px 14px;max-height:70vh;overflow:auto}
ul.steps{margin:0;padding-left:18px;display:grid;gap:4px;font:12.5px/1.5 var(--mono);color:var(--muted)}
p.note{margin:0;color:var(--muted)}details.more{margin-top:12px}details.more>summary{cursor:pointer;color:var(--muted);font-size:13px;margin-bottom:10px}details.more>summary:hover{color:var(--ink)}.chk-list{display:grid;gap:2px;max-height:min(52vh,420px);overflow:auto;margin:0 -6px;padding:0 6px}.chk{display:flex;align-items:center;gap:10px;padding:7px 8px;border-radius:8px;font-size:13.5px;cursor:pointer}.chk:hover{background:var(--card-2)}.chk input{width:16px;height:16px;accent-color:var(--accent);margin:0}.chk .faint{color:var(--faint)}.limit{display:flex;align-items:center;justify-content:space-between;gap:12px 20px;flex-wrap:wrap}.limit-text{display:grid;gap:2px;min-width:0}.limit-text small{color:var(--muted);font-size:12.5px}.limit-do{display:flex;align-items:center;gap:8px}.limit-do input{height:32px;border:1px solid var(--rule);border-radius:8px;background:var(--card);color:var(--ink);padding:0 10px;font:inherit;font-size:13px}.limit-do input[type=number]{width:72px}.limit-do input[name=repo]{width:200px}.tag-chips{display:flex;flex-wrap:wrap;gap:6px}.tag-chip{display:inline-flex;align-items:center;gap:4px;padding:2px 4px 2px 10px;border:1px solid var(--rule);border-radius:999px;font-size:12.5px}.tag-chip code{background:none;padding:0}.icon-btn.sm{width:22px;height:22px}.icon-btn.sm svg{width:12px;height:12px}
.jobs-card .sub-block{border-top:0;padding-top:14px}.card-foot.end{justify-content:flex-end}.jobs-card .card-foot.end{border-top:0;padding-top:2px}.kpi-sub .sep{color:var(--faint)}@media (max-width:640px){.kpi-sub .sep{display:none}}
.jt-head{border-bottom:0}.jt-head span,.jt-head .jt-num,.jt-head .jt-when{font-size:12px;font-weight:500;color:var(--faint)}.jt-row{border-bottom:0;border-radius:10px}
@media (max-width:760px){.kpis{grid-template-columns:minmax(0,1fr)}}
.region-list{display:grid;grid-template-columns:1fr;gap:6px}.region-list .note{font-size:12px;margin:0}.aws-add{display:flex;align-items:center;gap:10px;flex-wrap:wrap;justify-content:flex-end}details.change summary{cursor:pointer;list-style:none}details.change summary::-webkit-details-marker{display:none}details.change[open] summary{display:none}details.change select{max-width:260px}.gl-form{display:grid;gap:16px}.gl-form .field input{width:100%}.gl-form .field small{color:var(--muted)}.gl-form .field small a{color:var(--accent)}
.gl-then{display:grid;gap:10px;padding-top:18px;border-top:1px solid var(--rule-soft)}.gl-then h3{font-size:13px}.or-gitlab{margin-top:10px}.or-gitlab a{color:var(--accent);font-weight:550}
.picker{display:grid;gap:16px}.picker-fields{display:flex;flex-wrap:wrap;gap:12px 14px;align-items:flex-end}
.label-out{display:flex;align-items:center;gap:10px;min-width:0;padding:10px 10px 10px 16px;border-radius:12px;background:var(--card-2)}.label-out code{flex:1;min-width:0;overflow-x:auto;white-space:nowrap;font:13.5px/1.6 var(--mono)}.label-out .k{color:var(--muted)}.label-out .hl{color:var(--accent);font-weight:600}
.fits{display:flex;flex-wrap:wrap;align-items:center;gap:8px}.fit{display:inline-flex;align-items:center;gap:6px;padding:3px 10px 3px 4px;border:1px solid var(--rule);border-radius:999px;font-size:12px;font-weight:550}.fit .logo{border-radius:999px}
.fit small{color:var(--muted);font:500 11px/1 var(--mono);font-variant-numeric:tabular-nums}.fit small:not(:empty)::before{content:"·";margin-right:6px;color:var(--faint)}
.fit.no{opacity:.45;text-decoration:line-through;text-decoration-color:var(--faint)}
.picker-foot{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:10px;padding-top:14px;border-top:1px solid var(--rule-soft)}.picker-foot .button:disabled{opacity:.5;cursor:default}
@media (max-width:680px){.pool{grid-template-columns:16px 32px minmax(0,1fr) 32px}.pool.in-queue{grid-template-columns:16px 32px minmax(0,1fr) 32px 32px}.pool.in-queue .pool-now{grid-column:3}.pool.in-queue .icon-btn{grid-column:auto;grid-row:1}.pool.still{grid-template-columns:32px minmax(0,1fr) 32px}.pool.still .pool-now{grid-column:2}.pool.still .icon-btn{grid-column:3}.pool.still.bare{grid-template-columns:minmax(0,1fr) auto;grid-auto-flow:row}.pool.still.bare .pool-now{grid-column:1;grid-row:2}.pool.still.bare>.button{grid-column:2;grid-row:1}.pool-now{grid-column:3;grid-row:2;justify-content:flex-start}.pool .icon-btn{grid-column:4;grid-row:1}}
@media (max-width:980px){.layout{display:block}.side{position:relative;height:auto;padding:12px 16px}.side-foot{margin-top:2px;padding-top:0;gap:2px}.side-update{margin:8px 0}}@media (max-width:980px) and (hover:hover){.side .nav a,.side-search{position:relative}.side .nav a:hover::after,.side-search:hover::after{content:attr(aria-label);position:absolute;left:calc(100% + 10px);top:50%;transform:translateY(-50%);z-index:30;padding:5px 9px;border-radius:7px;background:var(--ink);color:var(--bg);font-size:12px;font-weight:500;white-space:nowrap;pointer-events:none;box-shadow:0 4px 14px rgba(0,0,0,.25)}}
@media (max-width:680px){.main{padding:0 16px 56px}.bar{padding:12px 0}.row{grid-template-columns:8px minmax(0,1fr)}.row-end{grid-column:2;justify-content:flex-start}}
:root .dlg{max-height:calc(100dvh - 44px);overflow-y:auto;white-space:normal;overscroll-behavior:contain;width:min(462px,calc(100vw - 28px));border:1px solid var(--rule);border-radius:14px;background:var(--card);color:var(--ink);box-shadow:0 12px 64px #000b;scrollbar-width:thin}
:root .dlg:focus{outline:none}
:root .dlg::backdrop{background:#000a;-webkit-backdrop-filter:blur(2px);backdrop-filter:blur(2px)}
@media (prefers-color-scheme:light){:root .dlg{background:#fff;box-shadow:0 10px 38px #1919231a,0 2px 6px #1919230c}:root .dlg::backdrop{background:#17171c38}}
:root .dlg .dlg-body{gap:16px;padding:21px 23px 17px}
:root .dlg .dlg-head{grid-template-columns:36px minmax(0,1fr) 28px;gap:12px}
:root .dlg .dlg-head.bare{grid-template-columns:minmax(0,1fr) 28px}
:root .dlg .dlg-head strong{color:var(--ink);font-size:18px;font-weight:600;letter-spacing:-.02em;line-height:1.25;text-wrap:balance}
:root .dlg .dlg-head small{color:var(--muted);font-size:13px;line-height:1.5}
:root .dlg .dlg-head>.logo{border-radius:26%}
:root .dlg .dlg-head>.logo[style*="accent-soft"]{border:1px solid var(--rule);background:var(--card-2)!important;color:var(--muted)!important}
:root .dlg .dlg-head .icon-btn{width:28px;height:28px;border:0;border-radius:6px;background:none;box-shadow:none;color:var(--muted)}
:root .dlg .dlg-head .icon-btn:hover{background:var(--select,var(--card-2));color:var(--ink)}
:root .dlg input:not([type=checkbox]):not([type=radio]):not([type=hidden]):not([type=range]),:root .dlg select{height:36px;padding:0 11px;border:1px solid var(--rule);border-radius:8px;background:var(--bg);color:var(--ink);font-size:13.5px}
:root .dlg input::placeholder{color:var(--faint)}
:root .dlg input:focus,:root .dlg select:focus,.prompt-modal .perm-field input:focus{outline:1.5px solid var(--ink);outline-offset:-1px;border-color:transparent}
:root .dlg:has(.few>.picks){height:min(920px,calc(100dvh - 44px))}
:root .dlg .few .lt-find{width:100%;height:36px}:root .dlg .few .lt-find input:not([type=checkbox]):not([type=hidden]){height:auto;padding:0;border:0;background:none;outline:0}
:root .dlg .dlg-foot{align-items:center;gap:8px;padding-top:14px;border-top:1px solid var(--rule-soft)}
:root .dlg .dlg-danger{border-top:1px solid var(--rule-soft);border-radius:0 0 14px 14px;background:var(--card-2)}
:root .dlg .dlg-signin{border:1px solid var(--rule-soft);border-radius:12px;background:var(--card-2)}
:root .dlg :focus-visible{outline:2px solid var(--accent);outline-offset:2px}"#;

/// The design of December 2026 (near-black and white, Inter, quiet tonal controls), laid over the look above: its
/// colours for both of the system's appearances, its type, the side rail and the shared controls. Pages take it as
/// they are; each page's own parts follow it as they are redrawn.
const LOOK: &str = r#":root{color-scheme:light;--bg:#fff;--bg-deep:#f7f7f8;--card:#f8f8f9;--card-2:#f4f4f5;--raised:#efeff1;--select:#e6e6e9;--pressed:#e5e5e8;
--ink:#151518;--strong:#28282d;--muted:#45454c;--faint:#61616a;--rule:#e5e5e8;--rule-soft:#ececef;--stroke:#d7d7dc;--track:#dedee2;
--blue:#2376ff;--accent:var(--ink);--accent-hover:var(--ink);--accent-soft:var(--card-2);--action:linear-gradient(#165ef6,#0746e2);
--good:#08733d;--good-fill:#16945a;--good-soft:#e5f4eb;--bad:#b42e24;--bad-fill:#c5473c;--bad-soft:#fff0ee;--open:#b16a07;--open-ink:#925300;--open-soft:#fdf1df;
--pick-last:#f4f4f5;--sk:#f0f0f2;--sk-hi:rgba(255,255,255,.7);--shadow:0 1px 2px #17172108;--pop:0 10px 38px #1919231a,0 2px 6px #1919230c;
--sans:"Inter Variable",-apple-system,BlinkMacSystemFont,"Helvetica Neue",sans-serif;--small:11.5px;--body:12.5px;--label:12px;
--rail:clamp(190px,14.7vw,222px);--pad:clamp(24px,2.7vw,54px)}
:root[data-theme=dark]{color-scheme:dark;--bg:#090909;--bg-deep:#070707;--card:#111112;--card-2:#171718;--raised:#1c1c1e;--select:#222224;--pressed:#29292c;
--ink:#f5f5f6;--strong:#d6d6d9;--muted:#c0c0c4;--faint:#a3a3a9;--rule:#28282a;--rule-soft:#222224;--stroke:#303033;--track:#3d3d40;
--blue:#2376ff;--accent:var(--ink);--accent-hover:var(--ink);--accent-soft:var(--raised);--action:linear-gradient(#1f63f0,#174cdb);
--good:#73e499;--good-fill:#4cc777;--good-soft:#73e4991f;--bad:#ff8578;--bad-fill:#ff6b5c;--bad-soft:#ff857821;--open:#f8c681;--open-ink:#f8c681;--open-soft:#f8c6811f;
--pick-last:#171718;--sk:#171718;--sk-hi:rgba(255,255,255,.05);--shadow:none;--pop:0 5px 22px #0009}
html,body{background:var(--bg)}
body{font:400 var(--body)/1.35 var(--sans);letter-spacing:-.2px;font-variant-numeric:tabular-nums;-moz-osx-font-smoothing:grayscale}
h1,h2,h3{font-weight:625;letter-spacing:-.62px;line-height:1.2}b,strong{font-weight:560}small{font-size:var(--small)}
a{color:var(--ink)}::selection{background:var(--blue);color:#fff}
/* Blue is for data and what runs: charts, bars, progress; words and links stay neutral. */
.spark .a{fill:var(--blue)}.split .c0,.split-item .c0,.vs-bar .you,.slim i,.step-bar i,.dot.accent,body.busy::before{background:var(--blue)}.ring.accent .on{stroke:var(--blue)}
.spinner,.mini-spin,.progress li.now .tick,.button.secondary.working .mini-spin{border-top-color:var(--blue)}.lstep.running .ls{border-color:var(--blue);border-right-color:transparent}
.jt-state.accent{color:var(--blue)}.jt-state.accent i{background:var(--blue)}.check input,.chk input{accent-color:var(--blue)}.pool.moved{box-shadow:none;background:var(--card-2)}
.qsec-open,details.add-runner>summary,.use-steps a,.more-link,.gl-form .field small a,.or-gitlab a{color:var(--ink);font-weight:550}
:focus-visible{outline:1.5px solid var(--ink);outline-offset:1px;border-radius:6px}
.page-title{font-size:23px;letter-spacing:-.62px}h2{font-size:19px}.card-head h2,.card h2{font-size:15px;letter-spacing:-.3px}
.layout{grid-template-columns:var(--rail) minmax(0,1fr)}
.main{max-width:1510px;padding:20px var(--pad) 40px}
.bar{padding:0 0 21px;min-height:36px}
/* (Over the page beside it: what opens from here may be wider than it.) */
.side{padding:0 10px 14px;background:var(--bg-deep);border-right:1px solid var(--rule);font-size:13px;font-weight:455;letter-spacing:-.26px;z-index:5}
.wordmark{display:flex;align-items:center;gap:7px;margin:21px 10px 25px;color:var(--ink)}
.wordmark svg{width:20px;height:20px;fill:currentColor}.wordmark strong{font-size:19.5px;font-weight:635;letter-spacing:-1.05px}
.brand-menu{margin:0 0 7px}
.brand-menu>summary{height:35px;gap:11px;padding:0 11px;border-radius:7px;font-size:13.5px;font-weight:550;letter-spacing:-.26px}
.brand-menu>summary .mark{width:17px;height:17px}.brand-menu>summary img.mark{border-radius:6px}
.brand-menu.has>summary:hover,.brand-menu[open]>summary{background:var(--card-2)}
.brand-menu>summary .chev{width:15px;height:15px;color:var(--faint);transform:none;fill:currentColor}
/* (With no others to switch to: the name alone, in the same place.) */
.brand-name{height:35px;gap:11px;margin:0 0 7px;padding:0 11px;font-size:13.5px;font-weight:550;letter-spacing:-.26px}.brand-name[hidden],.brand-name>svg.mark[hidden]{display:none}
.brand-name>span{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.brand-name>.mark{width:17px;height:17px;flex:0 0 17px;border-radius:6px;object-fit:cover;fill:currentColor;stroke:none}
.nav{gap:2px;margin-top:0}.nav.second{margin-top:10px}.nav.second::before{content:"";display:block;height:1px;margin:0 6px 10px;background:var(--rule)}
.nav a{height:33px;gap:11px;padding:0 11px;border-radius:7px;color:var(--strong);font-size:13px;font-weight:455;letter-spacing:-.26px;white-space:nowrap}
.nav a svg.ph{width:16px;height:16px;flex:0 0 16px;fill:currentColor;stroke:none;color:var(--muted)}
.nav a:hover{color:var(--ink);background:var(--card-2)}
.nav a[aria-current=true]{color:var(--ink);background:var(--select);box-shadow:none;font-weight:550}.nav a[aria-current=true] svg.ph{color:var(--ink)}
.nav a .version{margin-left:auto;font-size:11px;color:var(--faint);font-weight:455}
.nav-dot{flex:0 0 7px;width:7px;height:7px;margin:0 3px 0 auto;border-radius:50%;background:#e3a93b}.nav-dot[hidden]{display:none}.version+.nav-dot{margin-left:0}
.side-foot{padding:16px 0 0;gap:8px}
.side-update{border-radius:10px;background:var(--card);border-color:var(--rule);box-shadow:none;padding:11px}
.side-update small a{color:var(--ink)}
.card{gap:14px;padding:20px;border:1px solid var(--rule);border-radius:13px;background:var(--bg);box-shadow:none}
.card.missing{border-color:var(--rule)}
.button{height:30px;padding:0 12px;gap:7px;border-radius:8px;color:var(--bg);background:var(--ink);font-size:12.5px;font-weight:550;letter-spacing:-.2px;box-shadow:none;transition:background .14s,filter .14s}
.button:hover{transform:none;background:var(--ink);filter:brightness(.9)}
:root[data-theme=dark] .button{color:#0c0c0d;background:#f5f5f6}:root[data-theme=dark] .button:hover{filter:brightness(.88)}
.button.primary,:root[data-theme=dark] .button.primary{color:#fff;background:var(--action);box-shadow:0 1px 3px #0e25872b,inset 0 1px 1px #ffffff38}
.button.primary:hover{background:var(--action);filter:brightness(.94)}
.button.secondary,:root[data-theme=dark] .button.secondary,.chip{height:28px;min-height:28px;padding:0 10px;border:1px solid var(--stroke);border-radius:8px;color:var(--ink);background:var(--card-2);font-size:12.5px;font-weight:500;box-shadow:none}
:root:not([data-theme=dark]) .button.secondary,:root:not([data-theme=dark]) .chip{background:linear-gradient(#fff,#fafafa);box-shadow:0 1px 2px #17172108}
.button.secondary:hover,.chip:hover,:root:not([data-theme=dark]) .button.secondary:hover,:root:not([data-theme=dark]) .chip:hover{background:var(--pressed);border-color:var(--stroke);filter:none}
.button.danger,:root[data-theme=dark] .button.danger{height:28px;border-radius:8px;color:var(--bad);background:var(--card-2);border:1px solid var(--stroke)}
.pill{height:20px;padding:0 8px;gap:5px;font-size:var(--small);font-weight:550;background:var(--card-2)}
.tabs{padding:2px;gap:1px;border-radius:22px;border:1px solid var(--stroke);background:var(--card-2)}
.tab{height:22px;display:inline-flex;align-items:center;padding:0 13px;border-radius:20px;font-size:var(--label);font-weight:455;color:var(--muted)}
.tab:hover{background:var(--pressed);color:var(--ink)}
.tab[aria-selected=true]{background:var(--bg);color:var(--ink);font-weight:580;box-shadow:0 1px 5px #0000001a}
:root[data-theme=dark] .tab[aria-selected=true]{background:#fafafa;color:#0c0c0d}
input[type=text],input[type=password],input[type=number],input[type=search],select,textarea{height:30px;border:1px solid var(--stroke);border-radius:8px;background:var(--card-2);color:var(--ink);font-size:12.5px}
input::placeholder{color:var(--faint)}
.menu-pop{border:1px solid var(--rule);border-radius:10px;background:var(--bg);box-shadow:var(--pop)}
:root[data-theme=dark] .menu-pop{background:#1a1a1c;border-color:#3a3a3e}
.menu-pop a{font-size:12.5px;border-radius:7px}.menu-pop a:hover{background:var(--card-2)}
@media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
/* A job's page: a line of where it ran and how long, its details a press away, its log without a card. */
.job-strip{display:flex;align-items:center;flex-wrap:wrap;gap:8px 22px;min-height:50px;padding:8px 0;border-bottom:1px solid var(--rule);font-size:12.5px;color:var(--muted)}
.job-strip>span{display:inline-flex;align-items:center;gap:7px;white-space:nowrap}.job-strip strong{color:var(--ink);font-weight:560}.job-strip .strong{color:var(--ink);font-weight:560}
.job-strip svg.ph{width:15px;height:15px;fill:currentColor;color:var(--faint)}.job-strip .logo{border-radius:4px}.strip-more{margin-left:auto}.strip-more[aria-expanded=true]{background:var(--pressed)}
.job-details[open]{padding:14px 0 18px;border-bottom:1px solid var(--rule)}.job-details .card{margin-top:14px}
.job-why{display:grid;gap:8px;margin:14px 0 0;padding:12px 14px;border-radius:10px;background:var(--bad-soft)}.job-why .jt-why{white-space:normal;font-size:12.5px}.job-asks{margin:14px 0 0}
.log-card,.log-card.card{margin-top:22px;padding:0;border:0;border-radius:0;background:none;box-shadow:none;gap:12px}
.log-card .card-head h2{font-size:19px}.log-card .card-sub{color:var(--faint)}
.log-card .log-search{width:200px;height:28px;border-radius:8px;border-color:var(--stroke)}
.log-card .log-tools .chip{height:28px}
.log-steps{display:grid;gap:6px}.lstep+.lstep{border-top:0}
.lstep>summary{height:36px;padding:0 12px;border-radius:9px;background:var(--card-2);font-size:12.5px}.lstep>summary:hover,.lstep[open]>summary{background:var(--raised)}
.lstep .lines{padding:6px 0 10px}
/* Sections, not cards: a page's parts sit on the page, ruled apart, their lists hairline rows that light up on hover. */
.main .cards{gap:0}
.main .cards>.card,.main .cards>section.card{padding:22px 0 24px;border:0;border-top:1px solid var(--rule);border-radius:0;background:none;box-shadow:none}
.main .cards>.card:first-child{border-top:0;padding-top:2px}
.main .cards>.card.missing{border:1px dashed var(--rule);border-radius:13px;padding:20px;margin:12px 0}
.main .card-head h2,.main .card.big>.card-head h2{font-size:17px;letter-spacing:-.45px}
.main .card-sub{color:var(--faint);font-size:12px}
.pools,.qsecs{border:0;border-radius:0;overflow:visible;gap:0}
.pool,.qsec>summary,.qsec.flat{background:none;border-radius:10px}
.pool+.pool,.qsec+.qsec{border-top:1px solid var(--rule-soft)}
.pool:hover,.qsec>summary:hover{background:var(--card-2)}
.pool.route::before{width:20px;height:20px;background:none;color:var(--faint);font-weight:500;font-variant-numeric:tabular-nums}
.pool.route .logo,.pool .logo{border-radius:6px}
.pool-main strong,.pool.route .pool-main strong{font-size:13px;font-weight:560}.pool-main small{color:var(--muted)}
.pool-add{height:28px;border-color:var(--stroke);border-radius:8px;font-size:12.5px;background:var(--card-2)}
.q-head svg.ph{width:17px;height:17px;fill:currentColor;color:var(--faint)}.q-head h2{font-size:19px}
.strategy{display:inline-flex;align-items:center;gap:5px;height:22px;padding:0 9px;border-radius:999px;border:1px solid var(--stroke);color:var(--muted);font-size:var(--small);font-weight:500}
.strategy svg.ph{width:12px;height:12px;fill:currentColor}.strategy.auto{border-color:transparent;background:var(--blue);color:#fff}
.q-note{margin:6px 0 12px}.q-label{border-color:var(--stroke);border-radius:8px}.q-label code{font-size:12px}
.limits{gap:0}.limits>.limit{padding:11px 0;border-top:1px solid var(--rule-soft)}.limits>.limit:first-child{border-top:0}
.limit-text strong{font-weight:560}.limit-text small{color:var(--muted)}
.default-machine .logo{border-radius:9px;background:var(--card-2)!important;color:var(--ink)!important}
.prov-list{gap:0}
.prov-card{padding:16px 12px;margin:0 -12px;border:0;border-radius:12px;background:none}
.prov-card+.prov-card{border-top:1px solid var(--rule-soft);border-radius:0 0 12px 12px}
.prov-card:hover{transform:none;box-shadow:none;background:var(--card-2);border-radius:12px}
.prov-main strong{font-size:14px;font-weight:580}
.lim{border-color:var(--stroke);border-radius:999px;font-size:var(--small)}
/* The queue page's placement: a segmented choice, its tally a line beneath. */
.seg-any{display:inline-flex;gap:1px;padding:2px;border:1px solid var(--stroke);border-radius:22px;background:var(--card-2)}
.seg-any label{height:24px;padding:0 13px;border-radius:20px;cursor:pointer;color:var(--muted);font-size:var(--label)}
.seg-any label:has(input:checked){background:var(--bg);color:var(--ink);font-weight:580;box-shadow:0 1px 5px #0000001f}
:root[data-theme=dark] .seg-any label:has(input:checked){background:#fafafa;color:#0c0c0d}
.seg-any label input{position:absolute;opacity:0;pointer-events:none}
.seg-any label:has(input[value=auto]:checked){background:var(--action);color:#fff}
/* A job's placement: the runner it ran on first, then the others weighed, each with when it would be over and its cost. */
.decide{margin-top:18px;padding:14px 16px 12px;border:1px solid var(--rule);border-radius:13px;background:var(--card)}
.decide-head{display:flex;align-items:center;gap:10px;margin-bottom:6px;font-size:12.5px}.decide-head svg.ph{width:15px;height:15px;fill:currentColor}.decide-head strong{font-weight:560}
.decide-head>span{display:inline-flex;align-items:center;gap:5px}.decide-note{margin-left:auto;font-size:var(--small)}
.dec-row{display:grid;grid-template-columns:minmax(0,1.3fr) minmax(80px,1.6fr) 80px 76px 92px;gap:14px;align-items:center;height:34px;padding:0 10px;border-radius:9px;font-size:12.5px;color:var(--strong)}
.dec-row.dec-cols{height:24px;color:var(--faint);font-size:var(--small)}
.dec-row .fig{text-align:right;font-variant-numeric:tabular-nums}
.dec-row.ran{background:var(--card-2);color:var(--ink);font-weight:500}
.dec-name{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.dec-bar{height:6px;border-radius:3px;background:var(--track);overflow:hidden}.dec-bar i{display:block;height:100%;border-radius:3px;background:var(--faint)}.dec-row.ran .dec-bar i{background:var(--blue)}
.dec-tag{display:inline-flex;align-items:center;height:20px;padding:0 8px;border-radius:6px;font-size:11px;font-weight:550;color:var(--muted);background:var(--card-2)}
.dec-tag.on{background:var(--blue);color:#fff}
.dec-also{padding:8px 10px 2px;color:var(--faint);font-size:var(--small)}
/* Providers as a table: each a row to its page. */
.prov-head,.prov-row{display:grid;grid-template-columns:minmax(0,2.1fr) minmax(0,1.5fr) 70px 84px 150px 20px;gap:18px;align-items:center}
.prov-head{height:32px;padding:0 10px;border-bottom:1px solid var(--rule);color:var(--faint);font-size:var(--small)}
.prov-card.prov-row{margin:0;padding:10px;min-height:56px;border-radius:0;border-bottom:1px solid var(--rule-soft)}
.prov-card.prov-row+.prov-card.prov-row{border-top:0;border-radius:0}
.prov-card.prov-row:hover{border-radius:10px;background:var(--card-2)}
.prov-row .prov-top{display:flex;align-items:center;gap:12px;min-width:0}.prov-row .logo{border-radius:7px;flex:none}
.prov-row .prov-main strong{font-size:13px;font-weight:560}.prov-row .prov-main small{font-size:var(--small)}
.prov-row .rchips{display:flex;flex-wrap:wrap;gap:5px;margin:0;padding:0}
.prov-row .fig{text-align:right;font-variant-numeric:tabular-nums;color:var(--strong)}.prov-row .fig.live{color:var(--blue);font-weight:600}
.prov-row .prov-end{justify-content:flex-start}.prov-row>svg.ph{width:15px;height:15px;fill:currentColor;color:var(--faint)}
.prov-row:hover>svg.ph{color:var(--ink)}
@media (max-width:1100px){.prov-head{display:none}.prov-row{grid-template-columns:minmax(0,1fr) auto 20px}.prov-row .rchips,.prov-row .fig{display:none}}
/* The changelog: each version a line of its own, its notes beside it at reading width. */
#whats-new{display:grid;gap:0}
#whats-new .release{display:grid;grid-template-columns:150px minmax(0,720px);gap:24px;padding:22px 0;border-top:1px solid var(--rule-soft)}
#whats-new .release:first-child{border-top:0;padding-top:4px}
#whats-new .release-head{display:flex;flex-direction:column;align-items:flex-start;gap:4px}
#whats-new .release-head strong{font-size:15px;font-weight:620}#whats-new .release-head .mono{color:var(--faint);font-size:var(--small)}
#whats-new ul{margin:0;padding-left:16px;display:grid;gap:9px;color:var(--strong);line-height:1.55}
#whats-new li::marker{color:var(--faint)}
@media (max-width:900px){#whats-new .release{grid-template-columns:1fr;gap:8px}}
/* Lists of picks (Control plane, set-up pages): hairline rows, the one in use lit. */
.picks.page{gap:0;border:0}
.picks.page>.pick{margin:0;border:0;border-radius:10px;background:none;box-shadow:none}
.picks.page>.pick+.pick{border-top:1px solid var(--rule-soft);border-radius:0}
.picks.page>.pick:hover{background:var(--card-2);border-radius:10px}
.picks.page>.pick.act.in-use,.picks.page>.pick.current{background:var(--card-2);border-radius:10px}
/* Usage: what a period spent as bars on a ruled field; where it went, a row a group with its share. */
.uc{padding:18px 0 22px;border-bottom:1px solid var(--rule)}
.uc-head{display:flex;justify-content:space-between;margin-bottom:10px;font-size:var(--small)}
.uc-field{display:grid;grid-template-columns:repeat(var(--n),minmax(0,1fr));gap:4px;align-items:end;height:150px;background:repeating-linear-gradient(to top,var(--rule-soft) 0 1px,transparent 1px 37.5px);border-bottom:1px solid var(--rule)}
.uc-bar{display:flex;align-items:flex-end;height:100%;padding:0 12%}.uc-bar i{display:block;width:100%;border-radius:3px 3px 0 0;background:var(--blue)}.uc-bar:hover i{filter:brightness(1.2)}
.uc-axis{position:relative;height:22px;margin-top:6px;font-size:var(--small);color:var(--muted)}.uc-axis span{position:absolute;transform:translateX(-50%);white-space:nowrap}
.uc-axis span:last-child{transform:none;left:auto!important;right:0}
.ub{padding-top:22px}.ub .sec-head{margin-bottom:10px}
.ub-row{display:grid;grid-template-columns:minmax(0,1.4fr) minmax(0,2.4fr) 70px 110px 100px 90px 18px;gap:18px;align-items:center;height:44px;padding:0 6px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none;font-size:12.5px}
a.ub-row:hover{background:var(--card-2);border-radius:8px}
.ub-row.ub-cols{height:30px;color:var(--faint);font-size:var(--small);border-bottom-color:var(--rule)}
.ub-row .fig{text-align:right;font-variant-numeric:tabular-nums}.ub-name{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.ub-share{height:6px;border-radius:3px;background:var(--track);overflow:hidden}.ub-share i{display:block;height:100%;border-radius:3px;background:var(--blue)}
.ub-row>svg.ph{width:15px;height:15px;fill:currentColor;color:var(--faint)}
.ub-foot{display:flex;justify-content:space-between;align-items:center;margin-top:14px;font-size:var(--small)}
@media (max-width:1000px){.ub-row{grid-template-columns:minmax(0,1fr) 60px 90px 18px}.ub-share,.ub-row .fig:nth-of-type(2),.ub-row .fig:nth-of-type(3){display:none}}
/* Search: a line in the rail, a dialog of rows by kind. */
.side-search{display:flex;align-items:center;gap:10px;width:100%;height:34px;margin:2px 0 6px;padding:0 10px;border:0;border-radius:9px;background:none;color:var(--muted);font:inherit;font-size:13px;cursor:pointer;text-align:left}
.side-search:hover{background:var(--card-2);color:var(--ink)}.side-search svg.ph{width:16px;height:16px;fill:currentColor}.side-search span{flex:1}
.side-search kbd,.search-box kbd{font:inherit;font-size:11px;color:var(--faint)}
.search-dlg{width:min(620px,94vw);padding:0;backdrop-filter:none;margin-top:12vh;border:1px solid var(--rule);border-radius:14px;background:var(--card);box-shadow:0 24px 70px #0000004d}
.search-box{display:flex;align-items:center;gap:10px;height:50px;padding:0 16px;border-bottom:1px solid var(--rule)}
.search-box svg.ph{width:18px;height:18px;fill:var(--faint)}
.search-box input,.search-box input[type=search],.search-box input:focus{flex:1;height:100%;border:0;background:none;outline:none;padding:0;color:var(--ink);font:inherit;font-size:14.5px;box-shadow:none}
.search-list{max-height:min(420px,60vh);overflow:auto;padding:6px}
.search-kind{padding:10px 10px 4px;color:var(--faint);font-size:var(--small)}
.search-row{display:flex;align-items:baseline;gap:10px;padding:8px 10px;border-radius:8px;color:var(--ink);text-decoration:none;font-size:13px}
.search-row strong{font-weight:540;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:60%}.search-row small{color:var(--muted);font-size:var(--small);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.search-row.on,.search-row:hover{background:var(--select)}.search-row strong{flex:0 1 auto;min-width:0;max-width:none}.search-row small{flex:1 1 0;min-width:0}.search-row time{margin-left:auto;padding-left:8px;flex:none;color:var(--faint);font-size:var(--small);font-variant-numeric:tabular-nums}
.search-dlg .search-box input{border:0!important;box-shadow:none!important;background:none!important;outline:0!important}.search-dlg .search-box input::-webkit-search-cancel-button{display:none}
.search-none{padding:22px;text-align:center;color:var(--muted)}
/* Linked bins: the hovered step lit in every figure, the rest dimmed. */
.kpis.peeking svg.spark>g rect:not(.hit){opacity:.35}.kpis.peeking svg.spark>g.hl rect:not(.hit){opacity:1}
.kpis.peeking .kpi-sub{color:var(--ink)}
/* Routing: one queue at a time, its runners as a table */
.q-pick{position:relative}.q-pick>summary{list-style:none;display:inline-flex;align-items:center;gap:7px;font-weight:600}.q-pick>summary::-webkit-details-marker{display:none}.q-pick>summary svg.ph{width:15px;height:15px;fill:currentColor;color:var(--muted)}
.q-pick .menu-pop{left:0;right:auto;min-width:260px;padding:5px}.q-pick .menu-pop a{display:grid;grid-template-columns:18px minmax(0,1fr) auto;gap:9px;align-items:center;padding:8px 10px;border-radius:8px;color:var(--ink);text-decoration:none;font-size:13.5px}.q-pick .menu-pop a:hover,.q-pick .menu-pop a[aria-current="true"]{background:var(--raised)}.q-pick .menu-pop a small{color:var(--muted);font-size:12px}.q-pick .menu-pop svg.ph{width:15px;height:15px;fill:currentColor;color:var(--faint)}
.card-head .pick-end .button svg.ph{width:14px;height:14px;fill:currentColor;margin-right:2px}
.route-cols,.route-list .step-top{display:grid;grid-template-columns:16px 20px 22px minmax(120px,1fr) minmax(0,1.5fr) 130px 32px;gap:10px;align-items:center}
.route-cols{padding:0 14px 8px;margin-top:14px;border-bottom:1px solid var(--rule-soft);color:var(--muted);font-size:12px}.route-cols span:first-child{grid-column:1/5}.route-cols span:last-child{grid-column:6/8}
.route-list{margin:0;gap:0}.route-list .pool.step{border:0;border-bottom:1px solid var(--rule-soft);border-radius:0;background:none;padding:9px 14px}.route-list .pool.step:hover{background:var(--card)}
.route-list .step-num{width:auto;height:auto;border:0;background:none;color:var(--muted);font-size:12.5px;font-variant-numeric:tabular-nums}
.step-what{color:var(--muted);font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.step-state{font-size:12.5px;display:flex;align-items:center}.step-state .pill{height:20px;font-size:11px;padding:0 8px}
.avail{display:inline-flex;align-items:center;gap:6px}.avail::before{content:"";width:6px;height:6px;border-radius:50%;background:currentColor}.avail.ok{color:var(--good)}
@media (max-width:760px){.route-cols{display:none}.route-list .step-top{grid-template-columns:20px 22px minmax(0,1fr) auto 28px}.route-list .grip,.route-list .step-what{display:none}}
/* Jobs as a table */
.jl{display:grid}.jl-row{display:grid;grid-template-columns:minmax(150px,1.3fr) minmax(130px,1.1fr) minmax(110px,.9fr) 80px 52px 64px 70px 70px 92px;gap:12px;align-items:center;padding:10px 12px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none;font-size:13px}
a.jl-row:hover{background:var(--card)}.jl-head{color:var(--muted);font-size:12px;padding-top:0;padding-bottom:8px}
.jl-job{display:flex;gap:8px;align-items:flex-start;min-width:0}.jl-job>span{display:grid;min-width:0}.jl-job strong,.jl-wf strong{font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.jl-job svg.st{flex:none;margin-top:1px}
.jl-wf{display:grid;min-width:0}.jl-wf small{display:flex;gap:5px;align-items:center;color:var(--muted);font-size:12px;overflow:hidden;white-space:nowrap}.jl-wf small .logo{flex:none}
.jl-prov{display:flex;gap:7px;align-items:center;min-width:0}.jl-prov>span:last-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.jl-q{color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.jl .jt-why{display:block;font-size:12px;color:var(--muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.jl .jt-why.bad{color:var(--bad)}
.jl .open-job{opacity:0}.jl-row:hover .open-job{opacity:1}
.list-page .card-head{gap:10px;justify-content:flex-start}.list-page .card-head .list-filter{margin-left:auto}
@media (max-width:1100px){.jl-row{grid-template-columns:minmax(0,1.3fr) minmax(0,1fr) minmax(0,.9fr) 56px 64px 64px}.jl-q,.jl-row>.fig:nth-child(8),.jl .j-open{display:none}}
@media (max-width:640px){.jl-row{grid-template-columns:minmax(0,1fr) auto auto}.jl-wf,.jl-prov,.jl-row>.fig:nth-child(5){display:none}}
/* Loading shapes: hairline rows of shimmering bars */
.sk-rows{display:grid}.skr{display:grid;gap:16px;align-items:center;padding:13px 12px;border-bottom:1px solid var(--rule-soft)}
.skr .sk{margin:0;height:11px;border-radius:6px}.skr .sk:last-child:not(:nth-child(2)){justify-self:end}.skr .sk-ic{width:16px;height:16px;border-radius:50%}
.skr:nth-child(2) .sk{animation-delay:.08s}.skr:nth-child(3) .sk{animation-delay:.16s}.skr:nth-child(4) .sk{animation-delay:.24s}.skr:nth-child(5) .sk{animation-delay:.32s}.skr:nth-child(6) .sk{animation-delay:.4s}.skr:nth-child(n+7) .sk{animation-delay:.48s}
.sk-sec{margin-top:26px}.sk-sec .sk-h{width:140px;height:15px;margin:0 0 10px}.sk-tools{display:flex;gap:10px;align-items:center;margin:4px 0 14px}.sk-tools .loading-note{margin-left:auto}
.sk.sk-btn{display:block;width:96px;height:30px;margin:0;border-radius:8px}.sk.sk-btn.wide{width:150px}.sk.sk-btn.seg{width:120px;border-radius:9px}
.sk.hero-sk{height:96px;margin:0 0 12px;border-radius:14px}.sk-two{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1.2fr);gap:40px}.sk.block.tall{height:300px}

.log-hint{margin:12px 2px 0;color:var(--ink)}.log-steps>.loading-note{display:block;padding:6px 12px 2px}.sk-step{display:flex;align-items:center;gap:16px;height:36px;padding:0 12px 0 32px;border-radius:8px;background:var(--card-2)}.sk-step .sk{margin:0;height:10px;border-radius:5px}.sk-step .sk:last-child{width:28px;margin-left:auto}.sk-step:nth-child(2) .sk{animation-delay:.08s}.sk-step:nth-child(3) .sk{animation-delay:.16s}.sk-step:nth-child(4) .sk{animation-delay:.24s}@media (max-width:640px){.log-card .log-tools{width:100%}.log-tools .lt-find{flex:1 1 100%}.log-tools .lt-find input{width:100%}}
@media (max-width:760px){.sk-two{grid-template-columns:1fr}.skr{grid-template-columns:16px minmax(0,1fr) 60px!important}.skr .sk:nth-child(n+3):not(:last-child){display:none}}
.sk-job .sk-h{width:220px;height:13px;margin:0 0 10px}.sk-strip{display:grid;grid-template-columns:repeat(5,minmax(0,1fr));gap:18px;padding:16px 0;margin:14px 0 18px;border-top:1px solid var(--rule-soft);border-bottom:1px solid var(--rule-soft)}.sk-strip .sk{height:26px;margin:0;width:70%}
.set-tabs{margin:2px 0 18px;align-self:flex-start;width:max-content}
/* Control plane: the one in use as the page's head */
.plane-hero{display:flex;align-items:center;gap:16px;padding:20px 22px;border:1px solid var(--rule-soft);border-radius:16px;background:radial-gradient(circle,var(--rule) 1px,transparent 1.2px) 0 0/9px 9px,var(--card);background-blend-mode:normal;margin:0 0 26px;position:relative;overflow:visible}
.plane-hero::before{content:"";position:absolute;inset:0;border-radius:15px;background:linear-gradient(90deg,transparent 0,var(--card) 42%);pointer-events:none}.plane-hero>*{position:relative}
.plane-mark{width:52px;height:52px;flex:none;border-radius:14px;display:grid;place-items:center;background:linear-gradient(160deg,#3d8bff,#0a5cff);color:#fff;box-shadow:0 6px 18px rgba(10,92,255,.35)}.plane-mark svg{width:28px;height:28px}
.plane-main{display:grid;gap:3px;min-width:0;margin-right:auto}.plane-main strong{font-size:19px;font-weight:600}.plane-main small{display:flex;align-items:center;gap:6px;color:var(--muted);font-size:12.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.plane-main .addr{color:var(--faint);font-family:var(--mono,ui-monospace,monospace);font-size:12px}
.hero-ok{display:inline-flex;align-items:center;gap:6px;color:var(--good);font-size:13px;font-weight:500}.hero-ok svg{width:15px;height:15px;fill:currentColor}
.plane-hero .pick-end{gap:12px}
.plane-hero{flex-wrap:wrap;row-gap:14px}.plane-main{flex:1 1 auto}.plane-hero .pick-end{flex-wrap:wrap;row-gap:10px}
@media (max-width:560px){.plane-main{flex-basis:0}.plane-hero .pick-end{width:100%;justify-content:flex-start}.plane-hero .pick-end .button{margin-left:0}}
.list-page .card-head>.seg{margin:0}.jl .fig{text-align:right;font-variant-numeric:tabular-nums}
/* Workflows: job settings beside the workflow */
.wf-two{display:grid;grid-template-columns:minmax(0,.9fr) minmax(0,1.25fr);gap:44px;align-items:start}.wf-left .list-title:first-child{margin-top:0}.wf-left .dm-card{padding:0;border:0;background:none}
.wf-qs{display:grid}.wf-q{display:grid;grid-template-columns:18px minmax(0,1fr) auto;gap:10px;align-items:center;padding:11px 4px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none}.wf-q:hover{background:var(--card)}.wf-q svg.ph{width:16px;height:16px;fill:currentColor;color:var(--faint)}.wf-q span{display:grid}.wf-q strong{font-size:13.5px;font-weight:500}.wf-q small{color:var(--muted);font-size:12px}.wf-q code{font-size:12px;color:var(--muted)}
.wf-do{display:flex;gap:8px;margin-top:16px;flex-wrap:wrap}.wf-do svg.ph{width:14px;height:14px;fill:currentColor}
.wf-right>.card{padding:0;border:0;background:none}
.code-win{border:1px solid var(--rule-soft);border-radius:12px;background:var(--card);overflow:hidden;margin:10px 0 6px}.code-file{display:flex;align-items:center;gap:8px;padding:10px 14px;border-bottom:1px solid var(--rule-soft);font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:12px;color:var(--muted)}.code-file svg.ph{width:15px;height:15px;fill:currentColor}
.code-lines{margin:0;padding:10px 8px;counter-reset:ln;font-size:12.5px;line-height:1.75;overflow-x:auto}.cl{display:block;padding:0 10px 0 44px;position:relative;border-radius:6px;white-space:pre}.cl::before{counter-increment:ln;content:counter(ln);position:absolute;left:8px;width:22px;text-align:right;color:var(--faint)}.cl.on{background:var(--raised);font-weight:600}.cl.on::before{color:var(--ink)}.cl .hl{background:none;color:inherit}
@media (max-width:1000px){.wf-two{grid-template-columns:1fr;gap:26px}}
.seg-links a[aria-current="true"]{background:var(--bg);color:var(--ink);font-weight:580;box-shadow:0 1px 5px #0000001f}
.wf-left .default-machine{grid-template-columns:36px minmax(0,1fr) auto;row-gap:10px}.wf-left .default-machine .dm-spec{grid-column:2/4;grid-row:2;justify-content:flex-start;flex-wrap:wrap}.wf-left .default-machine>button,.wf-left .default-machine>.button{grid-column:3;grid-row:1}
/* A job waiting for a machine */
.wait-state{display:grid;justify-items:center;text-align:center;padding:70px 20px 80px;margin-top:10px;background:radial-gradient(ellipse 260px 90px at 50% 64px,rgba(35,118,255,.16),transparent 70%)}
.wait-art{position:relative;display:flex;align-items:center;margin-bottom:18px}.wait-art .plane-mark{transform:rotate(-8deg);z-index:1}
.wait-prov{position:relative;width:52px;height:52px;margin-left:-8px;border-radius:14px;display:grid;place-items:center;background:var(--card);border:1px solid var(--rule);transform:rotate(6deg);z-index:2;box-shadow:var(--shadow)}.wait-prov svg.ph{width:26px;height:26px;fill:currentColor;color:var(--muted)}
.wait-prov i{position:absolute;right:-6px;bottom:-6px;width:20px;height:20px;border-radius:50%;display:grid;place-items:center;background:var(--bg);color:var(--open)}.wait-prov i svg{width:18px;height:18px;fill:currentColor}
.wait-state h2{margin:0 0 6px;font-size:20px}.wait-state p{margin:0;color:var(--muted);font-size:13.5px;max-width:460px}.wait-state .button{margin-top:16px}
/* Tablet and phone: the rail becomes icons only; tables keep their key columns */
@media (max-width:980px){
.layout{display:grid!important;grid-template-columns:60px minmax(0,1fr)!important}
.side{position:sticky!important;top:0;height:100vh!important;padding:14px 8px!important;align-items:center;overflow:visible!important;z-index:5}
.side .wordmark strong,.side .brand-menu>summary>span,.side .brand-menu .chev,.side-search>span,.side-search>kbd,.side .nav a>span,.side .version,#side-update{display:none!important}
.side .wordmark{justify-content:center;padding:6px 0 0;margin:0 0 16px}
.side .nav{align-items:center;width:100%}.side .nav a,.side-search{width:40px!important;height:40px!important;padding:0!important;justify-content:center;gap:0!important;margin:0 auto}
.side .nav a{position:relative}.side .nav-dot{position:absolute;top:7px;right:7px;margin:0}
.side .brand-menu{width:40px;margin:0 auto 6px}.side .brand-menu>summary{width:40px;height:40px;padding:0!important;justify-content:center}
.side .brand-menu .menu-pop{position:absolute;left:46px;top:0;min-width:250px;z-index:20}
.side .brand-name{width:40px;height:40px;margin:0 auto 6px;padding:0;justify-content:center}.side .brand-name>span{display:none}
.side .nav.second{margin-top:8px;padding-top:8px}.side-foot{margin-top:auto;width:100%}
.main{padding-left:24px!important;padding-right:24px!important}
.rt{--cols:minmax(0,1.4fr) minmax(0,1fr) 70px minmax(0,.9fr) 70px 70px!important}.rt-head>span:nth-child(3),.rt-head>span:nth-child(8),.rec-row>.c-br,.rec-row>.fig:nth-child(8){display:none}
}
@media (max-width:640px){
.layout{grid-template-columns:52px minmax(0,1fr)!important}.side{padding:12px 6px!important}
.main{padding-left:14px!important;padding-right:14px!important}
.bar{flex-wrap:wrap;gap:10px}.page-title{font-size:22px}
.rt{--cols:minmax(0,1fr) auto 64px!important;--bleed:10px}.rt-head>span:nth-child(2),.rt-head>span:nth-child(4),.rt-head>span:nth-child(7),.rec-row>.c-repo,.rec-row>.c-jobs,.rec-row>.fig:nth-child(7){display:none}
.jt2{--jt:minmax(0,1fr) minmax(0,.8fr) minmax(0,1fr) 56px!important}.jrow>.j-mach,.jrow>.fig:nth-child(4),.jrow>.fig:nth-child(5),.jrow>.j-open,.j-head>span:nth-child(3),.j-head>span:nth-child(4),.j-head>span:nth-child(5),.j-head>span:nth-child(8){display:none}
.kpis.four{grid-template-columns:1fr 1fr!important}.kpi .kpi-num,.kpi strong{font-size:24px}
.sec-head{flex-wrap:wrap;gap:8px}.where-ran,.ov-where{flex-wrap:wrap}
.job-strip{grid-template-columns:1fr 1fr!important;row-gap:14px}
.uc{overflow-x:auto}
}
@media (max-width:640px){.tl-row{grid-template-columns:minmax(0,1fr) minmax(0,1.1fr) 58px!important;gap:10px!important}.tl-row>:nth-child(2),.tl-row>:nth-child(3),.tl-row>:nth-child(4){display:none!important}.rec-open{padding-left:8px!important;padding-right:8px!important}}
@media (max-width:640px){.list-page .card-head{flex-wrap:wrap}.list-page .card-head .list-filter{margin-left:0;width:100%}.list-page .list-filter .log-search{flex:1;min-width:0}
.plane-main small{white-space:normal}.plane-main .nw{white-space:nowrap}.plane-main .addr{word-break:break-all;white-space:normal}
.card-head{flex-wrap:wrap;row-gap:10px}.card-head .pick-end{flex-wrap:wrap;justify-content:flex-start}}
@media (max-width:640px){a.addr{display:block;max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.pick-main,.pick>span{min-width:0}}
.strat-switch{display:inline-flex;padding:2px;gap:1px;border-radius:22px;border:1px solid var(--stroke);background:var(--card-2)}.strat-switch button{display:inline-flex;align-items:center;gap:6px;height:24px;padding:0 12px;border:0;border-radius:20px;background:none;color:var(--muted);font:inherit;font-size:12.5px;font-weight:500;cursor:pointer}.strat-switch button svg.ph{width:13px;height:13px;fill:currentColor}.strat-switch button:hover{color:var(--ink)}.strat-switch button[aria-pressed="true"]{background:var(--blue,#2376ff);color:#fff}
.strat-note{font-size:12.5px}
@media (max-width:760px){.strat-note{display:none}}
.route-cols,.route-list .step-top{grid-template-columns:16px 20px 22px minmax(120px,1fr) minmax(0,1.4fr) 110px 80px 80px 32px!important}.route-cols span:nth-child(2){grid-column:5}.route-cols span:nth-child(3){grid-column:6}.route-cols span:nth-child(4){grid-column:7;text-align:right}.route-cols span:nth-child(5){grid-column:8/9;text-align:right}
.step-est{font-size:12.5px;text-align:right;font-variant-numeric:tabular-nums;color:var(--ink)}.step-est.best{color:var(--good)}
.route-preview{display:inline-flex;align-items:center;gap:6px;margin-left:auto;color:var(--muted);font-size:12.5px}.route-preview strong{color:var(--ink);font-weight:500}.route-preview svg.ph{width:14px;height:14px;fill:currentColor}.route-preview.reading{opacity:.55}
.q-note{display:flex;align-items:center;gap:12px;flex-wrap:wrap}
@media (max-width:760px){.route-list .step-top{grid-template-columns:20px 22px minmax(0,1fr) auto 64px 28px!important}.route-list .step-est[data-est-cost]{display:none}.route-preview{margin-left:0}}
/* Moving the control plane */
.mv-route{display:grid;grid-template-columns:minmax(0,1fr) auto minmax(0,1fr);align-items:center;gap:20px;padding:18px 22px;border:1px solid var(--rule-soft);border-radius:14px;background:linear-gradient(90deg,var(--card),var(--card-2));max-width:920px}
.mv-end{display:flex;gap:12px;align-items:center;min-width:0}.mv-end:last-child{justify-content:flex-end}.mv-end span{display:grid;gap:2px;min-width:0}.mv-end small{color:var(--muted);font-size:12px}.mv-end strong{font-size:13.5px}.mv-end code{font-size:12px;color:var(--muted)}
.mv-arrow{display:flex;align-items:center;gap:8px;color:var(--faint)}.mv-arrow::before,.mv-arrow::after{content:"";width:90px;height:1px;background:var(--rule)}.mv-arrow svg.ph{width:16px;height:16px;fill:currentColor}
.mv-rows{display:grid;max-width:920px}.mv-row{display:flex;align-items:center;gap:16px;padding:12px 0;border-bottom:1px solid var(--rule-soft)}.mv-row>span:first-child{display:grid;gap:2px;margin-right:auto;min-width:0}.mv-row strong{font-size:13.5px;font-weight:500}.mv-row small{color:var(--muted);font-size:12.5px}@media (max-width:560px){.mv-row{flex-wrap:wrap;row-gap:10px}.mv-row>span:first-child{flex:1 1 160px}.mv-row>.pick-end:has(input:not([type=hidden])),.mv-row .limit-do{flex:1 1 100%}.mv-row .limit-do input:not([type=hidden]){flex:1;min-width:0}}
.mv-ok,.mv-warn{display:inline-flex;align-items:center;gap:6px;font-size:12.5px;color:var(--good)}.mv-warn{color:var(--open)}.mv-ok svg,.mv-warn svg{width:15px;height:15px;fill:currentColor}
.mv-foot{display:flex;justify-content:flex-end;gap:8px;max-width:920px;margin-top:18px}.mv-foot svg.ph{width:14px;height:14px;fill:currentColor;margin-left:4px}
@media (max-width:640px){.mv-route{grid-template-columns:1fr}.mv-arrow{transform:rotate(90deg);justify-self:center}.mv-arrow::before,.mv-arrow::after{width:20px}.mv-end:last-child{justify-content:flex-start}}
/* Updates: the control plane's head, releases as rows */
.hero-side{display:grid;justify-items:end;gap:3px}.hero-side>span{display:inline-flex;align-items:center;gap:6px}.hero-side small{font-size:12px}.plane-hero .button{margin-left:8px}
.rels{display:grid;max-width:1020px}.rel{border-bottom:1px solid var(--rule-soft)}.rel>summary{display:grid;grid-template-columns:80px minmax(0,1fr) auto 100px 18px;gap:14px;align-items:center;padding:13px 8px;list-style:none;cursor:pointer;border-radius:10px}.rel>summary::-webkit-details-marker{display:none}.rel>summary:hover{background:var(--card)}
.rel-v{font-variant-numeric:tabular-nums;color:var(--muted);font-size:13px}.rel>summary strong{font-weight:500;font-size:13.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.rel-date{font-size:12.5px;text-align:right}.rel>summary svg.ph{width:14px;height:14px;fill:currentColor;color:var(--faint);transition:transform .15s}.rel[open]>summary>svg.ph{transform:rotate(90deg)}.rel>summary .pill,.rel>summary .lim{grid-column:3}
.rel[open]{background:var(--card);border:1px solid var(--rule-soft);border-radius:14px;margin:6px 0}.rel[open]>summary:hover{background:none}
.rel ul{margin:0;padding:0 24px 18px 114px;display:grid;gap:8px;font-size:13px;line-height:1.55;color:var(--strong)}
@media (max-width:640px){.rel>summary{grid-template-columns:56px minmax(0,1fr) 16px}.rel>summary .pill,.rel>summary .lim,.rel-date{display:none}.rel ul{padding:0 14px 14px 30px}}
/* Repositories: a row each, public ones with their switch */
.rrs{display:grid;max-width:920px}.rr{display:flex;align-items:center;gap:14px;padding:11px 2px;border-bottom:1px solid var(--rule-soft)}.rr>span:first-child{display:grid;gap:2px;margin-right:auto;min-width:0}.rr strong{font-size:13.5px;font-weight:500;overflow:hidden;text-overflow:ellipsis}.rr small{color:var(--muted);font-size:12.5px}.rr-private{font-size:12.5px}
/* A long list: its search, its rows, more of them */
.few{display:grid;gap:6px;justify-items:start}.few>.rrs,.few>.chk-list,.few>.limits,.few>.picks{width:100%}.few>.picks>:nth-child(1 of :not([hidden])){border-top:0}.few:has(input[type=search]:not(:placeholder-shown))+.picks{display:none}.few>.rrs{max-width:none}.few>.chk-list{width:calc(100% + 12px)}.few [hidden]{display:none!important}.few-do{display:flex;align-items:center;gap:12px;min-height:32px;margin-top:6px;font-size:12.5px;font-variant-numeric:tabular-nums}.rr .pick-end{gap:10px;flex:none}.few .rr strong{overflow-wrap:anywhere}
.sw-form{margin:0}.switch{position:relative;width:38px;height:22px;border-radius:11px;border:0;background:var(--stroke);cursor:pointer;padding:0;transition:background .15s}.switch i{position:absolute;top:3px;left:3px;width:16px;height:16px;border-radius:50%;background:#fff;transition:left .15s;box-shadow:0 1px 3px #0004}.switch[aria-checked="true"]{background:var(--blue,#2376ff)}.switch[aria-checked="true"] i{left:19px}
.prov-list+.sec-head{margin-top:30px}
.rels{max-width:none}.rel ul{padding:2px 24px 18px 116px!important;list-style:disc}.rel>summary .rel-date{font-family:inherit}
.rel>summary{grid-template-columns:80px minmax(0,1fr) minmax(96px,auto) 100px 18px}.rel>summary .rel-date{grid-column:4}.rel>summary .pill,.rel>summary .lim{justify-self:end}
/* Routing, as the design: the queue's tools, the route card (its weave), the runners table */
.routing{display:grid}
.queue-tools{display:flex;align-items:center;justify-content:space-between;gap:10px;margin:2px 0 12px;flex-wrap:wrap}.queue-tools .q-head{display:flex;align-items:center;gap:8px;flex-wrap:wrap}.queue-tools .pick-end{display:flex;gap:8px}
.default-token{font-size:11.5px;padding:2px 7px;border:1px solid var(--rule);border-radius:6px;color:var(--muted);background:var(--card)}
.route-stage{border:1px solid var(--rule-soft);border-radius:14px;padding:12px 14px 12px;background:var(--bg,transparent)}
.strategy-bar{display:flex;align-items:center;gap:12px;flex-wrap:wrap}.strategy-bar .strat-note{color:var(--muted);font-size:11.5px}.strategy-bar .sample-pick{margin-left:auto}
.strat-switch .mode-mark svg,.strategy .mode-mark svg{width:13px;height:13px}.mode-mark{display:inline-flex}
.sample-pick .menu-pop{right:0;left:auto;min-width:280px}.sample-pick .menu-pop a{display:grid;grid-template-columns:16px minmax(0,1fr);gap:2px 8px;align-items:center}.sample-pick .menu-pop small{grid-column:2;color:var(--faint)}
.flow{position:relative;display:grid;grid-template-columns:repeat(3,minmax(0,1fr));height:147px;align-items:center;margin:-4px 0 34px}
.flow canvas{position:absolute;inset:0;width:100%;height:100%;pointer-events:none;-webkit-mask-image:linear-gradient(transparent,#000 38%,#000 62%,transparent);mask-image:linear-gradient(transparent,#000 38%,#000 62%,transparent)}
.flow-node{position:relative;display:grid;justify-items:center;justify-self:center;width:210px;max-width:100%;text-align:center;color:var(--ink);text-decoration:none;border-radius:12px}
.flow-node>.logo{background:#1b1b1e}.flow-node>.logo,.flow-core{border-radius:14px!important;box-shadow:inset 0 1px 3px #ffffff40,inset 0 -3px 5px #0005,0 6px 12px #000a,0 0 20px #0049ff8a}
.flow-core{display:grid;place-items:center;width:51px;height:51px;background:linear-gradient(155deg,#2476ff,#0648ff 60%,#0022ae);color:#fff;box-shadow:inset 0 2px 3px #ffffff80,0 5px 16px #000a,0 0 24px #0051ffaf}.flow-core svg{width:33px;height:33px;fill:#fff}.flow-core.waiting{background:var(--raised)}.flow-core.term{background:#1b1b1e}.flow-core.term svg{width:26px;height:26px;fill:#fff}.flow-core.waiting svg{width:24px;height:24px;fill:var(--muted)}
.flow-node>span:last-child{position:absolute;top:calc(100% + 8px);max-width:100%;display:grid;gap:3px;padding-inline:3px;text-shadow:0 1px 4px #000}
.flow-node b{font-size:13px;font-weight:550;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.flow-node small{color:var(--muted);font-size:11.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.route-foot{display:flex;align-items:center;gap:12px;border-top:1px solid var(--rule-soft);padding-top:12px;font-size:12px}.route-foot .pick-end{margin-left:auto;display:flex;align-items:center;gap:8px}.route-foot .q-label code{font-size:12px}
.route-need{display:inline-flex;align-items:center;gap:6px;color:var(--muted);font-size:12px;margin-right:10px}.route-need svg.ph{width:14px;height:14px;fill:currentColor}.route-method{display:inline-flex;align-items:center;gap:6px;color:var(--muted);font-size:12px;text-decoration:none}.route-method svg.ph{width:14px;height:14px;fill:currentColor}
.pv-notes{display:grid;margin-top:10px;border-top:1px solid var(--rule-soft)}.pv-row{display:flex;align-items:center;gap:12px;padding:10px 0;border-bottom:1px solid var(--rule-soft)}.pv-row>span{display:grid;gap:2px;margin-right:auto;min-width:0}.pv-row strong{font-size:12.5px;font-weight:550}.pv-row small{color:var(--muted);font-size:11.5px}.pv-notes p{margin:10px 0 2px;font-size:11.5px}.pv-row .button svg.ph{width:13px;height:13px;fill:currentColor;margin-left:4px}
.route-runners{margin-top:8px}.route-runners .sec-head{margin-top:26px}.route-runners .sec-tools{display:flex;align-items:center;gap:8px}.route-runners .sec-tools svg.ph{width:14px;height:14px;fill:currentColor;margin-right:2px}
.route-runners .pool-add{display:none}
.route-cols,.route-list .step-top{grid-template-columns:16px 18px 22px minmax(110px,1fr) minmax(0,1.25fr) minmax(110px,1fr) 76px 76px 92px 28px!important;gap:8px!important}
.route-cols{padding:0 12px 8px!important;margin-top:0!important}
.route-cols>span:nth-child(1){grid-column:1/5}.route-cols>span:nth-child(2){grid-column:5}.route-cols>span:nth-child(3){grid-column:6}.route-cols>span:nth-child(4){grid-column:7;text-align:right}.route-cols>span:nth-child(5){grid-column:8;text-align:right}.route-cols>span:nth-child(6){grid-column:9;text-align:right}
.route-list .step-top{min-height:44px;padding:0 12px!important}.route-list li{border-bottom:1px solid var(--rule-soft)}.route-list li.selected{background:var(--card);border-radius:10px;border-bottom-color:transparent}
.route-list .step-what{color:var(--muted);font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.route-list .step-est{text-align:right;font-variant-numeric:tabular-nums;font-size:12.5px}
.step-pick{text-align:right;color:var(--muted);font-size:11.5px;white-space:nowrap}
.sel-badge{display:inline-flex;align-items:center;gap:5px;padding:3px 8px;border-radius:6px;background:var(--blue,#2376ff);color:#fff;font-size:11.5px;font-weight:550}.sel-badge svg{width:11px;height:11px;fill:#fff}
.est-track{position:relative;display:block;height:6px;border-radius:3px;background:var(--rule);overflow:hidden;width:0}.est-track i{position:absolute;inset:0 auto 0 0;background:repeating-linear-gradient(135deg,var(--faint) 0 1.5px,transparent 1.5px 4px)}.est-track b{position:absolute;inset:0;background:var(--faint);opacity:.55;z-index:-0}
.route-list li.selected .est-track b{background:var(--blue,#2376ff);opacity:1}.est-track i{z-index:1}
.route-stage[data-mode="auto"]+.route-runners .for-manual,.route-stage[data-mode="manual"]+.route-runners .for-auto{display:none!important}
.route-stage[data-mode="auto"]+.route-runners .grip,.route-stage[data-mode="auto"]+.route-runners .step-num{visibility:hidden}
.route-runners:not(.route-stage+.route-runners) .for-auto{display:none!important}
.route-note{display:flex;align-items:center;justify-content:space-between;margin-top:14px}.route-note small{font-size:11.5px}.route-note svg.ph{width:13px;height:13px;fill:currentColor;margin-left:4px}
.step-top>.menu.step-menu summary{opacity:.55}.step-top:hover>.menu.step-menu summary{opacity:1}
@media (max-width:980px){.route-cols,.route-list .step-top{grid-template-columns:16px 18px 22px minmax(100px,1fr) minmax(0,1fr) 64px 64px 80px 28px!important}.route-cols>span:nth-child(3),.route-list .step-state{display:none}.route-cols>span:nth-child(4){grid-column:6}.route-cols>span:nth-child(5){grid-column:7}.route-cols>span:nth-child(6){grid-column:8}}
@media (max-width:640px){.flow{grid-template-columns:repeat(3,minmax(0,1fr));height:120px}.flow-node{width:100%}.flow-node b{font-size:12px}.route-cols{display:none!important}.route-list .step-top{grid-template-columns:18px 22px minmax(0,1fr) 70px 28px!important}.route-list .step-top .grip,.route-list .step-what,.route-list .step-state,.route-list [data-est-cost]{display:none}.route-list .step-pick{grid-column:4}.strategy-bar .sample-pick{margin-left:0}.queue-tools .pick-end{width:100%}}
.pv-notes[hidden]{display:none!important}
.route-list li.pool.step{padding:0!important;margin:0!important;border-radius:0;background:none;box-shadow:none}.route-list li.pool.step.selected{background:var(--card);border-radius:10px}
.route-list .step-main strong{font-weight:450;font-size:13px}
.route-list .step-num{width:auto!important;height:auto!important;border:0!important;background:none!important;color:var(--muted);font-size:12.5px;font-variant-numeric:tabular-nums}
.route-list .grip{color:var(--faint)}
/* Overview: the jobs pill and its counts, Recent runs' tools, columns that can be hidden */
.jobs-pill{display:inline-block}.jobs-pill>summary{display:inline-flex;align-items:center;gap:5px;list-style:none;cursor:pointer;padding:2px 7px 2px 6px;border-radius:7px;background:var(--card-2);box-shadow:inset 0 0 0 1px var(--rule-soft);color:var(--strong);font-size:11.5px}.jobs-pill>summary::-webkit-details-marker{display:none}.jobs-pill svg.ph{width:12px;height:12px;fill:currentColor}
.jobs-pill .menu-pop{min-width:230px;left:0;right:auto}.where-row{display:flex;justify-content:space-between;gap:14px;padding:6px 10px;font-size:12.5px}.where-row b{font-weight:500;font-variant-numeric:tabular-nums}
.ov-tools{display:flex;align-items:center;gap:4px}.ov-tools .button.ghost{background:none;box-shadow:none;border-color:transparent;color:var(--strong)}.ov-tools .button.ghost:hover{background:var(--card-2)}.ov-tools svg.ph{width:14px;height:14px;fill:currentColor;margin-right:5px}.ov-tools summary.on{color:var(--blue,#2376ff)}
.ov-find{display:inline-flex;align-items:center;gap:6px;height:28px;padding:0 9px;border-radius:8px;box-shadow:inset 0 0 0 1px var(--rule);color:var(--muted)}.ov-find[hidden]{display:none}.ov-find input{border:0;background:none;outline:0;color:var(--ink);font:inherit;font-size:12.5px;width:160px}.ov-find svg.ph{width:13px;height:13px;fill:currentColor}
.ov-menu .menu-pop{right:0;left:auto;min-width:160px}.ov-menu .menu-pop button{display:block;width:100%;text-align:left}.cols-pop label{display:flex;align-items:center;gap:8px;padding:6px 10px;font-size:12.5px;cursor:pointer}.cols-pop input{accent-color:var(--blue,#2376ff)}
.rt-none{padding:14px 15px;font-size:12.5px}
@media (min-width:1101px){.rt{--c-repo:minmax(0,1.08fr);--c-br:minmax(0,.98fr);--c-prov:minmax(110px,1fr);--c-cost:68px;--c-queued:82px;--cols:minmax(0,1.36fr) var(--c-repo) var(--c-br) minmax(76px,.69fr) var(--c-prov) 74px var(--c-cost) var(--c-queued)!important}
.rt.no-repo{--c-repo:0px}.rt.no-branch{--c-br:0px}.rt.no-prov{--c-prov:0px}.rt.no-cost{--c-cost:0px}.rt.no-queued{--c-queued:0px}
.rt.no-repo .c-repo,.rt.no-branch .c-br,.rt.no-prov .c-prov,.rt.no-cost .c-cost,.rt.no-queued .c-queued{visibility:hidden;overflow:hidden;min-width:0}}
.fig{justify-content:flex-end}.rec-row>.fig,.rt-head>.fig{justify-content:flex-end;text-align:right}
/* Runs and Jobs: tabs, count, then find, Status, Provider, Filter syntax */
.list-page .card-head{display:flex;align-items:center;gap:12px;flex-wrap:wrap}.list-count{font-size:12.5px}
.list-tools{margin-left:auto;display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.lt-find{display:inline-flex;align-items:center;gap:7px;height:28px;width:236px;padding:0 10px;border-radius:8px;box-shadow:inset 0 0 0 1px var(--rule);color:var(--muted)}.lt-find input{border:0;background:none;outline:0;color:var(--ink);font:inherit;font-size:12.5px;width:100%}.lt-find svg.ph{width:13px;height:13px;fill:currentColor;flex:none}
.lt-menu summary svg.ph{width:13px;height:13px;fill:currentColor;margin:0 2px}.lt-menu summary.on{box-shadow:inset 0 0 0 1px var(--blue,#2376ff)}
.lt-menu .menu-pop{right:0;left:auto;min-width:180px}.lt-menu:not(.syntax)>.menu-pop{max-height:min(60vh,420px);overflow:auto}.route-list .pool.step.still .step-top{grid-template-columns:28px minmax(0,1fr) 32px!important;gap:12px!important}.pc-sec{margin:0 0 26px}.pc-list{display:grid;border-top:1px solid var(--rule-soft)}.pc-item{border-bottom:1px solid var(--rule-soft)}.pc-row{display:grid;grid-template-columns:28px minmax(0,1fr) 150px 90px 32px;gap:12px;align-items:center;min-height:56px;padding:6px 4px}.pc-row.waiting{grid-template-columns:28px minmax(0,1fr) auto auto;border-bottom:1px solid var(--rule-soft)}.pc-name{display:grid;min-width:0}.pc-name strong{font-size:13.5px;font-weight:550;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.pc-name small{color:var(--muted);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.pc-kept{color:var(--muted);font-size:12.5px;text-align:right;font-variant-numeric:tabular-nums}@media (max-width:640px){.pc-row{grid-template-columns:28px minmax(0,1fr) auto 32px}.pc-kept{display:none}.pc-row.waiting{grid-template-columns:28px minmax(0,1fr) auto}.pc-row.waiting .pc-do{grid-column:2/4}}@media (max-width:640px){.rel>summary>strong{white-space:normal;overflow:visible;text-overflow:clip;line-height:1.35}}.pc-get{display:flex;align-items:center;gap:10px;flex-wrap:wrap;margin:2px 0 8px}.pc-get .button svg{width:15px;height:15px;margin-right:6px}.pc-get small{color:var(--muted);font-size:12.5px}.pc-code{font-size:13px;letter-spacing:.08em;padding:3px 8px;border-radius:6px;background:var(--card-2)}.pc-do{display:flex;gap:8px;align-items:center}.pc-note{margin:-4px 0 10px 44px;color:var(--muted);font-size:12px}.pc-tabs{display:flex;width:max-content;gap:2px;padding:3px;margin:2px 0 16px;border-radius:10px;background:var(--card-2)}.pc-tabs input{position:absolute;opacity:0;pointer-events:none}.pc-tabs label{padding:5px 14px;border-radius:8px;font-size:13px;font-weight:550;color:var(--muted);cursor:pointer}.pc-tabs input:checked+label{background:var(--bg);color:var(--ink);box-shadow:0 1px 2px #0003}.pc-add .pc-os{display:none}.pc-add:has(#pc-mac:checked) .pc-os-mac,.pc-add:has(#pc-windows:checked) .pc-os-windows,.pc-add:has(#pc-linux:checked) .pc-os-linux{display:block}
.pc-add .pc-get small a{color:inherit;text-decoration:underline;text-underline-offset:2px}.pc-add .pc-alt{margin:22px 0 10px;font-size:12.5px;font-weight:600;color:var(--muted)}.pc-app{display:flex;align-items:center;gap:14px;padding:14px;margin-bottom:16px;border-radius:14px;background:radial-gradient(120% 140% at 0 0,rgba(61,139,255,.16),transparent 60%),var(--card-2)}.pc-app .plane-mark{width:48px;height:48px;border-radius:13px}.pc-app .plane-mark svg{width:26px;height:26px}.pc-app>span:last-child{display:grid;gap:2px}.pc-app strong{font-size:15px}.pc-app small{color:var(--muted);font-size:12.5px}.pc-steps{list-style:none;counter-reset:pc;margin:0;padding:0;display:grid;gap:14px}.pc-steps li{counter-increment:pc;display:grid;grid-template-columns:22px minmax(0,1fr);column-gap:10px;row-gap:8px;align-items:center}.pc-steps li::before{content:counter(pc);display:grid;place-items:center;width:22px;height:22px;border-radius:50%;background:var(--card-2);color:var(--muted);font-size:11.5px;font-weight:600}.pc-steps li>span{font-size:13px;font-weight:550}.pc-steps li>:nth-child(n+2){grid-column:2;justify-self:start;max-width:100%}.pc-line{display:flex;align-items:center;gap:8px;max-width:100%;padding:8px 8px 8px 12px;border-radius:9px;background:var(--card-2)}.pc-line code{flex:1;min-width:0;font-size:12px;overflow-x:auto;white-space:nowrap}.pc-steps li>.pc-line{justify-self:stretch}.pc-steps li>[data-live]{justify-self:stretch}.pc-add .pc-wait{margin:0;display:flex;align-items:center;gap:9px;padding:11px 12px;border:1px dashed var(--rule);border-radius:10px;font-size:12.5px;color:var(--muted)}.pc-add .pc-wait i{flex:none;width:7px;height:7px;border-radius:50%;background:var(--blue);animation:pc-pulse 1.6s ease-in-out infinite}@keyframes pc-pulse{50%{opacity:.25}}@media (prefers-reduced-motion:reduce){.pc-add .pc-wait i{animation:none}}.pc-add [data-live]{display:grid;gap:8px}.pc-add .pc-ask{display:grid;grid-template-columns:28px minmax(0,1fr) auto auto;gap:12px;align-items:center;padding:9px 10px 9px 12px;border-radius:10px;background:var(--card-2)}.pc-add .pc-ask .pc-do{grid-column:auto}.pc-add .pc-ask .pc-name small{white-space:normal}.conn-state.warn{color:var(--warn,#d9a441)}.menu-pop button.danger{color:var(--bad,#e5484d)}.sk-rec{cursor:default}.sk-rec>span>.sk{display:block;height:9px;flex:none}.sk-rec .sk-ic{width:15px;height:15px;border-radius:50%;flex:none}.sk-rec>.fig{justify-content:flex-end}.route-stage[data-mode="auto"]+.route-runners .grip,.route-stage[data-mode="auto"]+.route-runners .step-num{display:none!important}.route-stage[data-mode="auto"]+.route-runners .pool.step{cursor:default}.route-stage[data-mode="auto"]+.route-runners .route-list .step-top,.route-stage[data-mode="auto"]+.route-runners .route-cols{grid-template-columns:0 0 22px minmax(110px,1fr) minmax(0,1.25fr) minmax(110px,1fr) 76px 76px 92px 28px!important}.route-stage[data-mode="auto"]+.route-runners .route-list .step-top{margin-left:-16px}.route-stage[data-mode="auto"]+.route-runners .route-list .step-top>.logo{grid-column:3}@media (max-width:980px){.route-stage[data-mode="auto"]+.route-runners .route-list .step-top,.route-stage[data-mode="auto"]+.route-runners .route-cols{grid-template-columns:0 0 22px minmax(100px,1fr) minmax(0,1fr) 64px 64px 80px 28px!important}}@media (max-width:640px){.route-stage[data-mode="auto"]+.route-runners .route-list .step-top{grid-template-columns:0 22px minmax(0,1fr) auto 28px!important;margin-left:-8px}.route-stage[data-mode="auto"]+.route-runners .route-list .step-top>.logo{grid-column:2}}@media (min-width:981px){.side .brand-menu .menu-pop{min-width:0;right:0;left:0}}.brand-menu .menu-pop a{min-width:0}.brand-menu .menu-pop a>span{min-width:0;overflow:hidden}.brand-menu .menu-pop a>span>*{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.seg.saving{pointer-events:none}.seg.saving button[aria-pressed=true]{animation:seg-pulse 1s ease-in-out infinite alternate}@keyframes seg-pulse{from{opacity:1}to{opacity:.55}}.lt-menu .menu-pop{width:max-content;max-width:min(360px,90vw)}.lt-menu .menu-pop a{display:flex;align-items:center;gap:9px;white-space:nowrap}.lt-menu .menu-pop a>svg.ph{flex:none;width:15px;height:15px;fill:currentColor;color:var(--faint)}.lt-menu .menu-pop a>.logo,.lt-menu .menu-pop a>img{flex:none}.lt-menu .menu-pop a>span:not(.logo){min-width:0;overflow:hidden;text-overflow:ellipsis}.lt-menu .menu-pop a[aria-current="true"]{background:var(--card-2);color:var(--ink)}
.syntax .menu-pop{width:min(420px,90vw);padding:10px}.lt-filter{display:flex;gap:6px;margin-bottom:10px}.lt-filter input{flex:1;min-width:0;height:28px;padding:0 9px;border-radius:7px;border:1px solid var(--rule);background:var(--bg,transparent);color:var(--ink);font:12px var(--mono,ui-monospace,monospace)}
.syntax .keys{display:grid;gap:4px;max-height:260px;overflow:auto;margin-bottom:8px}.key-row{display:grid;grid-template-columns:96px minmax(0,1fr);gap:8px;font-size:12px}.key-row code{font-size:11.5px;color:var(--ink)}.key-row small{color:var(--muted)}
.jl .open-job,.jl-row .open-job{opacity:1!important;visibility:visible!important}
.jl-row{min-height:49px}
.jl-row{padding:6px 12px;min-height:49px}.jl-row.jl-head{min-height:0;padding:0 12px 8px}.jl-wf small svg,.jl-wf small .logo{display:none}.jl-wf small{color:var(--muted)}
/* Run page: the state pill with its icon, counts by state */
.state-pill{display:inline-flex;align-items:center;gap:5px;height:24px;padding:0 9px 0 7px;border-radius:999px;font-size:12px;font-weight:500;background:var(--card-2);box-shadow:inset 0 0 0 1px var(--rule)}.state-pill svg.ph{width:14px;height:14px}
.state-pill.bad{color:var(--bad);background:color-mix(in srgb,var(--bad) 12%,transparent);box-shadow:none}.state-pill.good{color:var(--good);background:color-mix(in srgb,var(--good) 12%,transparent);box-shadow:none}.state-pill.accent{color:var(--blue,#2376ff);background:color-mix(in srgb,var(--blue,#2376ff) 12%,transparent);box-shadow:none}
.title-line .page-title{font-size:30px;letter-spacing:-.02em}
.st-counts{display:inline-flex;gap:12px;margin-left:14px}.st-count{display:inline-flex;align-items:center;gap:5px;font-size:12.5px;color:var(--muted)}.st-count b{color:var(--ink);font-weight:500}.st-count svg.ph{width:14px;height:14px}
.prov-pill summary svg.ph{width:13px;height:13px;fill:currentColor;margin-right:5px}.prov-pill .where-row>span{display:inline-flex;align-items:center;gap:7px}.j-head .fig svg.ph{width:12px;height:12px;fill:currentColor;margin-right:4px;vertical-align:-2px}.sec-head h2 .st-counts{font-weight:400}
/* Job page: Job ID, Switch job, Routing & timing behind its button, the log's tools and steps as the design */
.title-line{display:flex;align-items:center;gap:12px}.title-line .pick-end{margin-left:auto}.title-line{flex-wrap:wrap;row-gap:8px}.title-line .page-title{flex-shrink:0;max-width:100%;overflow-wrap:anywhere}
.id-chip{display:inline-flex;align-items:center}.id-chip>summary{list-style:none;cursor:pointer;height:24px;display:inline-flex;align-items:center;padding:0 8px;border-radius:7px;background:var(--card-2);box-shadow:inset 0 0 0 1px var(--rule);font-size:12px;color:var(--ink)}.id-chip>summary::-webkit-details-marker{display:none}.id-chip code{margin-left:8px;font-size:12px;cursor:copy}
.job-switch .menu-pop{min-width:240px;max-height:360px;overflow:auto}.job-switch .menu-pop a{display:flex!important;align-items:center;gap:8px}.job-switch summary svg.ph{width:13px;height:13px;fill:currentColor;margin-right:5px}
.job-route[hidden]{display:none!important}.prompt-hosts{display:inline-flex;margin:0 0 12px}.prompt-hosts label{display:inline-flex}.prompt-hosts input{position:absolute;opacity:0;pointer-events:none}.prompt-hosts span{padding:0 12px;height:28px;display:inline-flex;align-items:center;border-radius:7px;font-size:12.5px;color:var(--muted);cursor:pointer}.prompt-hosts input:checked+span{background:var(--card);color:var(--ink);box-shadow:0 1px 2px rgba(0,0,0,.08)}.prompt-hosts input:focus-visible+span{outline:2px solid var(--blue)}.job-facts{display:grid;gap:6px;margin:0;padding:14px 18px;border-radius:12px;box-shadow:inset 0 0 0 1px var(--rule-soft);font-size:12.5px}.job-facts>div{display:grid;grid-template-columns:140px minmax(0,1fr);gap:14px}.job-facts dt{color:var(--faint)}.job-facts dd{margin:0;color:var(--strong);overflow-wrap:anywhere}.job-facts dd a{color:inherit}.job-facts dd .faint{margin-left:6px}.job-route{display:grid;gap:14px;margin-bottom:6px}
.strip-more.on{box-shadow:inset 0 0 0 1px var(--blue,#2376ff)}
.log-tools{display:flex;align-items:center;gap:8px}.log-tools .button svg.ph{width:13px;height:13px;fill:currentColor;margin-right:5px}.log-tools .lt-find{width:206px}
.err-btn{color:var(--bad)!important;box-shadow:inset 0 0 0 1px color-mix(in srgb,var(--bad) 45%,transparent)!important}.err-btn[hidden]{display:none}.err-btn svg.ph{fill:var(--bad)!important}
.log-tools [data-log-times].on{box-shadow:inset 0 0 0 1px var(--blue,#2376ff)}
/* (Of a step's marks only the running one's, where its time will be: the names stay in line.) */
.log-card .lstep:not(.running) .ls{display:none}.log-card .lstep.running .ls{order:1}.log-card .lstep.running .lcopy{order:2}@media (prefers-reduced-motion:reduce){.lstep.running .ls{animation:none}}
.log-card .lsm{font-family:inherit!important;color:var(--muted);font-variant-numeric:tabular-nums}
.log-card .lse{color:var(--bad);font-size:12px;margin-left:auto;margin-right:10px}.log-card .lse:empty{display:none}.log-card .lse:not(:empty)+.lsm{margin-left:0}
.lcopy{display:inline-flex;align-items:center;justify-content:center;width:24px;height:24px;margin-left:10px;border:0;border-radius:6px;background:none;color:var(--muted);cursor:pointer}.lcopy:hover{background:var(--raised,var(--card-2));color:var(--ink)}.lcopy svg{width:14px;height:14px;fill:currentColor}.lcopy.done{color:var(--good)}
.log-card{background:none!important;box-shadow:none!important;border:0!important;padding:0!important}.log-card .log-steps{display:grid;gap:6px}.log-card .lstep{border-radius:8px}.log-card .lstep>summary{background:var(--card-2);border-radius:8px;box-shadow:inset 0 0 0 1px var(--rule-soft)}.log-card .card-head{padding:0 0 12px}
.job-route .pv{padding:16px 18px;border-radius:12px;background:var(--card-2);box-shadow:inset 0 0 0 1px var(--rule-soft)}.job-route .job-start{padding:14px 18px}.job-route .job-start .card-head{padding:0 0 8px}.job-route .job-start h2{font-size:13px}.job-route .job-start ul.steps{margin:0;padding:0;list-style:none;display:grid;gap:4px}.job-route .job-start ul.steps li{font:12.5px/1.5 inherit;font-family:inherit!important;color:var(--muted)}.job-route .job-start ul.steps li::before{content:none!important}
/* Workflows: the inventory, and Set up workflow */
.list-head{display:flex;align-items:center;gap:10px;margin:6px 0 14px;font-size:13px}.list-head .list-tools{margin-left:auto}
.list-head>strong,.list-head>.faint{white-space:nowrap}
/* Check workflow: the paste box, each job as it routes. */
.yaml-in{display:block;width:100%;min-height:420px;resize:vertical;padding:14px 16px;border:1px solid var(--rule);border-radius:10px;background:var(--card-2);color:var(--ink);font:12.5px/1.55 var(--mono);tab-size:2;white-space:pre;overflow:auto}.yaml-in:focus{outline:2px solid var(--blue,#2376ff);outline-offset:1px}
.chk-rows{display:grid;margin:6px 0 12px;border-top:1px solid var(--rule-soft)}.chk-row{display:grid;gap:4px;padding:11px 2px;border-bottom:1px solid var(--rule-soft);overflow-wrap:anywhere}.chk-row small{color:var(--muted);font-size:12.5px}
.chk-id{display:flex;align-items:center;justify-content:space-between;gap:10px}.chk-id strong{font-weight:580;font-family:var(--mono);font-size:13px}.chk-st{font-size:12px;font-weight:550;padding:2px 8px;border-radius:99px;white-space:nowrap;background:var(--card-2);color:var(--muted)}.chk-st.good{background:var(--good-soft);color:var(--good)}.chk-st.warn{background:var(--open-soft,var(--card-2));color:var(--open)}
.chk-row .warn-text{color:var(--open)}.wf-left>.button{margin-top:4px;justify-self:start}
.wf-row.im-row{grid-template-columns:minmax(0,1fr) minmax(0,1fr) minmax(0,1.4fr) 80px 210px 24px}.im-size{font-variant-numeric:tabular-nums;color:var(--muted);text-align:right}.im-end{display:flex;justify-content:flex-end;min-width:0}.im-end .pill{height:22px;font-size:11.5px;padding:0 9px}.im-ours{margin-top:34px}.im-how{display:grid;gap:8px;max-width:560px;margin:0 auto;padding:0 16px 24px}.im-how pre{margin:0 0 8px}.im-whose{margin:-6px 0 14px}.im-said{display:block;margin-top:4px;font-family:var(--mono);font-size:12px;overflow-wrap:anywhere}.set-page .limit-do.im-size{align-self:center}
.wf-table{display:grid}.wf-runs[hidden],.wf-idle[hidden]{display:none}.wf-idle-btn b{font-weight:600;font-variant-numeric:tabular-nums}.wf-idle-btn[aria-pressed="true"]{background:var(--card-2);border-color:var(--rule)}.wf-unread{margin:10px 2px;font-size:12.5px}
.wf-row{display:grid;grid-template-columns:minmax(0,1.3fr) minmax(0,1.2fr) minmax(0,1fr) 210px 90px 24px;gap:14px;align-items:center;min-height:44px;padding:0 2px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none;font-size:13px}
.wf-row[hidden]{display:none}.wf-row:not(.wf-head):hover{background:var(--card-2)}.wf-head{min-height:32px;color:var(--muted);font-size:12px}
.wf-name,.wf-repo,.wf-queue{display:flex;align-items:center;gap:9px;min-width:0}.wf-name strong{font-weight:550;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.wf-repo span,.wf-queue span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.wf-queue svg.ph,.wf-repo svg.ph{width:15px;height:15px;fill:var(--muted);flex:none}.wf-name svg.ph{width:15px;height:15px;flex:none}
.wf-bars{display:flex;gap:2px;align-items:center}.wf-bars i{width:6px;height:15px;border-radius:2px;background:var(--faint)}.wf-bars i.good{background:var(--good)}.wf-bars i.bad{background:var(--bad)}.wf-bars i.accent{background:var(--blue,#2376ff)}.wf-bars i.open{background:#e3a93b}
.wf-go{display:flex;justify-content:flex-end;color:var(--muted)}.wf-go svg.ph{width:15px;height:15px;fill:currentColor}
.lt-menu .menu-pop button{display:block;width:100%;text-align:left;background:none;border:0;color:var(--ink);font:inherit;font-size:13px;padding:7px 10px;border-radius:6px;cursor:pointer}.lt-menu .menu-pop button:hover{background:var(--card-2)}
.lt-menu summary span{max-width:180px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.wf-two.setup{grid-template-columns:minmax(0,.75fr) minmax(0,1fr);gap:56px}
.set-rows{display:grid}.set-row{display:flex;align-items:center;gap:12px;min-height:58px;border-bottom:1px solid var(--rule-soft)}.key-steps .set-row{padding:12px 0}.set-row>span:first-child{display:grid;gap:2px}.set-row strong{font-weight:550;font-size:13.5px}.set-row small{color:var(--muted);font-size:12px}.set-row code{font-size:12px}.set-row .button svg.ph{width:13px;height:13px;fill:currentColor;margin-right:5px}
.set-row.elig{border-bottom:0}.set-row.elig .marks{display:flex!important;align-items:center;gap:5px;font-size:13px}.set-row.elig .marks>span:last-child{margin-left:4px}.set-row.elig a{font-size:12px;margin-left:auto}
.wf-actions{display:grid;grid-template-columns:minmax(0,1fr);gap:12px}.wf-actions .sec-head{display:flex;align-items:center;justify-content:space-between}.wf-actions .button svg.ph{width:13px;height:13px;fill:currentColor;margin-right:6px}
.wf-mode{display:flex;align-items:center;gap:12px;font-size:12.5px}
.wf-actions.gl{margin-top:28px}
@media (max-width:980px){.im-row>.im-size{display:none}.im-row.wf-row{grid-template-columns:minmax(0,1fr) auto 24px}.im-row>.wf-repo{display:none}.wf-row{grid-template-columns:minmax(0,1fr) minmax(0,1fr) 24px}.wf-row>.wf-queue,.wf-row>.wf-bars,.wf-row>.faint{display:none}.wf-two.setup{grid-template-columns:1fr}}
.rt-none[hidden]{display:none!important}.set-row .pick-end{margin-left:auto}.wf-two.setup .list-title,.wf-actions .sec-head h2{font-size:18px;font-weight:600;margin:0}.wf-two.setup .wf-left .list-title{min-height:34px;display:flex;align-items:center;margin-bottom:4px}.wf-actions .sec-head{min-height:34px}.wf-two.setup{align-items:start}
/* Providers: Connections, one row a runner */
.conn-head{margin:10px 0 8px}.conn-head h2{font-size:18px;font-weight:600;margin:0}.conn-head .count{color:var(--muted);font-size:13px;font-weight:400;margin-left:4px}
.conn-row{display:grid;grid-template-columns:minmax(0,1.25fr) minmax(0,1.1fr) minmax(0,1.3fr) .5fr .6fr minmax(0,1.55fr) .9fr 24px;gap:14px;align-items:center;min-height:49px;padding:0 2px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none;font-size:13px}
.conn-row[hidden]{display:none}.conn-row:not(.conn-top):hover{background:var(--card-2)}.conn-top{min-height:32px;color:var(--muted);font-size:12px}
.conn-name{display:flex;align-items:center;gap:9px;min-width:0}.conn-name>span:last-child{display:grid;gap:1px;min-width:0}.conn-name strong{font-weight:500}.conn-name small{color:var(--muted);font-size:11.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.conn-slots{display:flex;align-items:center;gap:10px;padding-right:6px}.slots{display:flex;gap:3px;flex:1 1 40px;max-width:130px}.slots i{flex:1;height:9px;border-radius:2px;background:var(--rule)}.slots i.on{background:var(--blue,#2376ff)}.slots.meter{height:9px;border-radius:3px;background:var(--rule);overflow:hidden}.slots.meter i{display:block;height:100%;flex:none}.slots-n{min-width:62px;color:var(--muted);font-size:12px;font-variant-numeric:tabular-nums;white-space:nowrap}
.conn-state{display:inline-flex;align-items:center;gap:7px;font-size:12.5px}.conn-state i{width:6px;height:6px;border-radius:50%;background:currentColor}.conn-state.good{color:var(--good)}.conn-state.open{color:#e3a93b}.conn-state.none{color:var(--muted)}.conn-state.bad{color:var(--bad)}
.conn-use,.qsec-use{display:grid;gap:5px;min-width:0}.use-top{display:flex;justify-content:space-between;gap:10px;font-size:12px;white-space:nowrap;font-variant-numeric:tabular-nums}.use-bar{height:5px;border-radius:3px;background:var(--rule);overflow:hidden}.use-bar i{display:block;height:100%;border-radius:3px;background:var(--blue,#2376ff)}.use-bar.low i{background:#e3a93b}.qsec-use{flex:none;width:min(240px,48%)}@media (max-width:640px){.qsec.flat:has(>.qsec-use){display:grid;gap:9px}.qsec-use{width:100%}.qsec.flat:has(>.qsec-val){flex-wrap:wrap;row-gap:2px}.qsec.flat:has(>.qsec-val)>.qsec-main{flex:1 1 auto}}
.bar .pick-end .button svg.ph{width:14px;height:14px;fill:currentColor;margin-right:6px}
.row-form{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
@media (max-width:1240px){.conn-row{grid-template-columns:minmax(0,1.3fr) minmax(0,1.3fr) .5fr .6fr minmax(0,1.6fr) .95fr 24px}.conn-row>:nth-child(2){display:none}}
@media (max-width:980px){.conn-row{grid-template-columns:minmax(0,1fr) auto 24px}.conn-row>:nth-child(3),.conn-row>:nth-child(4),.conn-row>:nth-child(5),.conn-top>:nth-child(6),.conn-use:empty{display:none}.conn-row:not(.conn-top){row-gap:9px;padding:11px 2px}.conn-row>.conn-use{grid-column:1/-1;grid-row:2;padding-left:35px}}
/* A provider's page: the strip, Capacity beside Used by, its account, recent runs */
.prov-strip{display:grid;grid-template-columns:repeat(6,minmax(0,1fr));gap:16px;padding:18px 18px;margin:8px 0 26px;border-radius:12px;box-shadow:inset 0 0 0 1px var(--rule);background:var(--card)}.prov-strip>div{display:grid;gap:6px}.prov-strip>div:last-child{text-align:right}.prov-strip span{color:var(--muted);font-size:12px}.prov-strip strong{font-size:15px;font-weight:500;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.prov-cols{display:grid;grid-template-columns:1fr 1fr;gap:72px;margin-bottom:34px}.prov-cols .sec-head,.prov-acct .sec-head{display:flex;align-items:center;justify-content:space-between;min-height:34px;margin-bottom:4px}.prov-cols h2,.prov-acct h2{font-size:18px;font-weight:600;margin:0}.prov-cols h2 .count{color:var(--muted);font-size:13px;font-weight:400;margin-left:4px}
.prov-cols .button svg.ph{width:13px;height:13px;fill:currentColor;margin-right:6px}
.cap-name{display:flex;align-items:center;gap:8px;margin:14px 0 2px;font-size:13px}.cap-name .menu,.cap-name details{margin-left:auto}
.toggle-look{display:inline-block;width:34px;height:20px;border-radius:999px;background:var(--rule);position:relative;margin-right:8px;vertical-align:middle}.toggle-look i{position:absolute;top:3px;left:3px;width:14px;height:14px;border-radius:50%;background:#fff;transition:left .15s}.toggle-look.on{background:var(--blue,#2376ff)}.toggle-look.on i{left:17px}
.unit-box{display:inline-flex;align-items:center;justify-content:space-between;gap:16px;min-width:116px;height:30px;padding:0 10px;border-radius:8px;box-shadow:inset 0 0 0 1px var(--rule);font-size:12.5px}.unit-box small{color:var(--muted)}
.used-rows{display:grid}.used-row{display:grid;grid-template-columns:18px minmax(0,1fr) 120px 18px;gap:8px;align-items:center;min-height:43px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none;font-size:13px}.used-row:hover{background:var(--card-2)}.used-row svg.ph{width:15px;height:15px;fill:var(--muted)}.used-row .faint{display:inline-flex;align-items:center;gap:6px;font-size:12px}.used-row .mode-mark svg{width:12px;height:12px}
.prov-acct{margin-bottom:34px}.prov-acct .qsecs{display:grid}
@media (max-width:980px){.prov-strip{grid-template-columns:repeat(2,1fr)}.prov-cols{grid-template-columns:1fr;gap:28px}}
.prov-acct .qsecs>*>summary,.prov-acct .qsecs>.qsec.flat,.prov-acct .qsecs>div:not(.qsec){padding-left:0!important;padding-right:0!important}.prov-acct .qsecs{gap:0}
/* Usage: four tiles choosing the chart */
.u-tiles{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:12px;margin:6px 0 22px}
.u-tile{display:grid;gap:8px;padding:16px 16px 18px;border-radius:12px;cursor:pointer;box-shadow:inset 0 0 0 1px transparent;transition:background .12s}.u-tile:hover{background:var(--card-2)}.u-tile input{position:absolute;opacity:0;pointer-events:none}
.u-tile:has(input:checked){background:var(--card);box-shadow:inset 0 0 0 1px var(--rule)}
.u-cap{display:flex;align-items:center;gap:7px;color:var(--muted);font-size:12.5px}.u-cap svg.ph{width:15px;height:15px;fill:currentColor}.u-tile:has(input:checked) .u-cap{color:var(--ink)}
.u-tile strong{font-size:24px;font-weight:600;letter-spacing:-.01em}
.u-chart{display:none}
main:has(.u-tile input[value=spend]:checked) .u-chart[data-m=spend],main:has(.u-tile input[value=time]:checked) .u-chart[data-m=time],main:has(.u-tile input[value=wait]:checked) .u-chart[data-m=wait],main:has(.u-tile input[value=jobs]:checked) .u-chart[data-m=jobs]{display:block}
@media (max-width:760px){.u-tiles{grid-template-columns:repeat(2,1fr)}}
/* Repositories: Connected, then recently active workflows */
.rp-head{margin:10px 0 8px}.rp-head h2{font-size:18px;font-weight:600;margin:0}.rp-head .count{color:var(--muted);font-size:13px;font-weight:400;margin-left:4px}
.rp-table{margin-bottom:34px}
.rp-row{display:grid;grid-template-columns:minmax(0,1.6fr) minmax(0,.9fr) minmax(0,.9fr) 210px 90px 24px;gap:14px;align-items:center;min-height:49px;padding:0 2px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none;font-size:13px}
.rp-row[hidden]{display:none}.rp-row:not(.rp-top):hover{background:var(--card-2)}.rp-top{min-height:32px;color:var(--muted);font-size:12px}
.bar .pick-end{display:flex;gap:8px;align-items:center}
@media (max-width:980px){.rp-row{grid-template-columns:minmax(0,1fr) auto 24px}.rp-row>:nth-child(2),.rp-row>:nth-child(3),.rp-row>:nth-child(4){display:none}}
/* Control plane: Services and Operations */
.plane-sec{margin-top:30px}.plane-sec .list-title{font-size:18px;font-weight:600;margin:0 0 8px}
.svc-rows{display:grid}.svc-row{display:grid;grid-template-columns:20px minmax(0,1fr) minmax(0,1fr) auto 24px;gap:10px;align-items:center;min-height:49px;border-bottom:1px solid var(--rule-soft);color:var(--ink);text-decoration:none;font-size:13px}.svc-row:hover{background:var(--card-2)}.svc-row strong{font-weight:500}.svc-row>svg.ph{width:16px;height:16px;fill:var(--muted)}.svc-row .faint{font-size:12.5px}@media (max-width:640px){.svc-row{grid-template-columns:20px minmax(0,1fr) auto 24px;row-gap:2px;padding:9px 0}.svc-row>:first-child{grid-row:1/3}.svc-row strong{grid-column:2}.svc-row .faint{grid-column:2;grid-row:2}.svc-row .svc-ok{grid-column:3;grid-row:1/3}.svc-row .wf-go{grid-column:4;grid-row:1/3}}
.svc-ok,.svc-warn{display:inline-flex;align-items:center;gap:6px;font-size:12.5px}.svc-ok{color:var(--good)}.svc-warn{color:#e3a93b}.svc-ok svg,.svc-warn svg{width:15px;height:15px;fill:currentColor}
.plane-hero .pick-end .button svg.ph{width:13px;height:13px;fill:currentColor;margin-right:6px}.bar .pick-end .button svg.ph{width:14px;height:14px;fill:currentColor;margin-right:6px}
.plane-sec .set-row .button svg.ph{width:13px;height:13px;fill:currentColor;margin:0 0 0 6px}.plane-sec .set-row .button svg.ph:first-child{margin:0 6px 0 0}
/* What SuperCI may do at GitHub: what it asks for anew, then all of it */
.gp-page{max-width:895px}.gp-say{margin:0 0 26px;color:var(--muted);font-size:13.5px;line-height:1.5}.gp-ask{padding:20px 22px;margin:0 0 36px;border-radius:14px;background:var(--card);box-shadow:inset 0 0 0 1px var(--rule)}.gp-ask h2,.gp-sec .sec-head h2{font-size:17px;font-weight:600;margin:0}.gp-ask>p{margin:6px 0 0;color:var(--muted);font-size:13px;line-height:1.5}.gp-ask b{color:var(--ink);font-weight:550}.gp-list{display:grid}.gp-ask .gp-list{margin:16px 0 18px;border-top:1px solid var(--rule-soft)}.gp-row{padding:12px 0;gap:24px}.gp-row small{line-height:1.5;max-width:640px}.gp-may{margin-left:auto;flex:none;color:var(--muted);font-size:12.5px}.gp-do{display:flex;flex-wrap:wrap;gap:8px;align-items:center}.gp-do .note{margin-left:6px}:root .button.gp-not{background:none;box-shadow:none;color:var(--muted)}:root .button.gp-not:hover{color:var(--ink)}.gp-sec{margin:0 0 36px}.gp-sec .gp-say{margin:4px 0 6px;font-size:13px}.gp-ask .pc-steps .note{margin:0}
@media (max-width:640px){.gp-ask{padding:16px}.gp-row{gap:14px}}
/* Settings: one column, rows without icon boxes */
.set-page{max-width:895px}.set-tabs{margin-bottom:6px}
.set-page .dm-card{background:none!important;box-shadow:none!important;border:0!important;padding:0!important}
.set-page .default-machine>.logo{display:none!important}.set-page .default-machine{padding-left:0!important;padding-right:0!important}
.set-head{margin:14px 0 4px}.set-head h2,.set-h{font-size:18px;font-weight:600;margin:0}.set-h{margin:30px 0 4px}
.set-page .set-row .button svg.ph{width:13px;height:13px;fill:currentColor;margin-left:6px}
.set-h.top{margin-top:14px}
.set-page .default-machine{display:flex!important;align-items:center;gap:12px;min-height:58px;padding-top:10px!important;padding-bottom:10px!important;border-bottom:1px solid var(--rule-soft)}.set-page .default-machine .dm-main{flex:1;min-width:0;display:grid;gap:2px}
svg.ph{stroke:none!important}.button svg.ph{fill:currentColor!important}
/* Settings: Access (people, keys, computers) */
.face{display:inline-grid;place-items:center;flex:none;border-radius:50%;background:var(--card-2);color:var(--muted);font-weight:600;object-fit:cover}
.set-row.who{min-height:62px}.set-row.who>span:not(.face):not(.pick-end){display:grid;gap:2px;min-width:0}.set-row.who>svg{width:18px;height:18px;flex:none;margin:0 7px;fill:var(--muted)}.set-row.who small{overflow-wrap:anywhere}.set-row.who strong span{color:var(--muted);font-weight:400}
.pairs{gap:16px!important}.pair-of{display:inline-flex;align-items:center;gap:8px;color:var(--muted);font-size:12.5px}.set-head.sub{margin-top:34px}
.join-code input{width:150px;height:36px;border:1px solid var(--rule);border-radius:8px;background:var(--card);color:var(--ink);text-align:center;font:14px var(--mono);letter-spacing:.08em;text-transform:uppercase}
@media (max-width:640px){.set-row.who{flex-wrap:wrap;padding:10px 0}.set-row.who>span:not(.face):not(.pick-end){flex:1}.set-row.who>.pick-end{flex:1 1 100%;margin-left:44px;flex-wrap:wrap}.pairs{flex-wrap:wrap}}
/* Whose sign-in this is, at the sidebar's bottom (`given::whose` in the dashboard) */
.whose{display:block;margin:0;padding:8px 0 0;border-top:1px solid var(--rule-soft)}.whose>summary{display:flex;align-items:center;gap:10px;height:40px;padding:0 8px;border-radius:8px;color:var(--ink)}.whose>summary:hover,.whose[open]>summary{background:var(--card-2)}.whose>summary>span:not(.face){flex:1;min-width:0;display:grid;line-height:1.25}.whose>summary strong,.whose>summary small{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.whose>summary strong{font-size:13px;font-weight:550}.whose>summary small{font-size:11.5px;color:var(--faint)}.whose>summary>b{font-size:10px;letter-spacing:1px;color:var(--faint)}
.whose-pop{position:fixed;left:10px;bottom:62px;z-index:20;width:230px;max-width:calc(100vw - 20px);padding:6px;border:1px solid var(--rule);border-radius:12px;background:var(--bg);box-shadow:0 18px 50px #0003;font-size:13px;font-weight:450}.whose-pop form{display:contents}.whose-pop a,.whose-pop button{display:flex;align-items:center;width:100%;min-height:32px;padding:6px 9px;box-sizing:border-box;border:0;border-radius:8px;background:none;color:var(--ink);font:inherit;text-align:left;text-decoration:none;cursor:pointer}.whose-pop a:hover,.whose-pop button:hover{background:var(--card-2)}:root[data-theme=dark] .whose-pop{background:#1a1a1c;border-color:#3a3a3e}
@media (max-width:980px){.whose>summary{width:40px;padding:0;margin:0 auto;justify-content:center}.whose>summary>span:not(.face),.whose>summary>b{display:none!important}.whose-pop{left:62px;bottom:12px}}
/* A team's server: setting it up, and how people sign in */
.layout.only{grid-template-columns:minmax(0,1fr)!important}.layout.only>.side{display:none!important}.layout.only>.main{max-width:860px}
.solo{display:grid;gap:22px;align-content:start;width:min(600px,100%);margin:0 auto;padding:clamp(20px,8vh,84px) 0 48px}main.solo{width:min(648px,100%);padding-left:24px;padding-right:24px}.solo>*{min-width:0}.solo h1{font-size:26px;font-weight:620;letter-spacing:-.035em;line-height:1.2;margin:0}.solo .lede{margin:8px 0 0;color:var(--muted);font-size:14.5px;line-height:1.5}.solo>.mark{width:30px;height:30px;margin-bottom:-2px}.solo .bar{margin:0;padding:0}.solo .picks.page{max-width:none}.solo>.waiting-for{justify-self:center;margin-top:18vh}.solo .waiting-for{margin:0}
.solo .gate-panel{width:100%;box-sizing:border-box}.gate-which{justify-self:start;margin:0;padding:3px;gap:2px;border:1px solid var(--rule-soft);border-radius:999px;background:var(--card-2)}.gate-which a{padding:6px 14px;font-size:13px}
.way{list-style:none;display:flex;flex-wrap:wrap;gap:6px 22px;margin:0;padding:0;color:var(--faint);font-size:12.5px;font-weight:500}.way li{display:flex;align-items:center;gap:8px;white-space:nowrap}.way .num{width:20px;height:20px;font-size:11px;background:var(--card-2);color:var(--faint)}.way .num svg{width:12px;height:12px}.way .now{color:var(--ink);font-weight:600}.way .now .num{background:var(--ink);color:var(--bg)}.way .done{color:var(--muted)}.way .done .num{background:var(--good-soft);color:var(--good)}
.solo-other{justify-self:start;color:var(--muted);font-size:13.5px;text-decoration:underline;text-underline-offset:3px}.solo-other:hover{color:var(--ink)}.solo-name{color:var(--muted);font-size:13.5px}.solo-name>summary{cursor:pointer;list-style:none}.solo-name>summary::-webkit-details-marker{display:none}.solo-name strong{color:var(--ink);font-weight:600}.solo-name>summary>span{margin-left:10px;text-decoration:underline;text-underline-offset:3px}.solo-name form{margin-top:12px}
.solo-ready{display:flex;align-items:center;gap:10px;margin:0;padding:12px 14px;border-radius:12px;background:var(--good-soft);color:var(--ink);font-size:13.5px}.solo-ready svg{width:16px;height:16px;flex:0 0 auto;color:var(--good)}.solo-ready strong{font-weight:600}.solo-foot{display:flex;align-items:center;justify-content:space-between;gap:12px;padding-top:14px;border-top:1px solid var(--rule-soft);color:var(--faint);font-size:12.5px}
.solo .deploy{width:100%;max-width:none;box-sizing:border-box;padding:26px;border:1px solid var(--rule);border-radius:16px;background:var(--card)}.solo .deploy h1{font-size:20px}.deploy-bar{height:4px;border-radius:4px;background:var(--card-2);overflow:hidden}.deploy-bar i{display:block;height:100%;border-radius:4px;background:var(--blue)}.deploy.stopped .deploy-bar i{background:var(--bad)}.solo .progress{padding-top:2px;border-top:0}.solo .progress li{font-size:14px}.solo .progress li small{margin-left:8px;color:var(--faint);font-size:12.5px}.solo .progress .took{margin-left:auto;font-variant-numeric:tabular-nums}
.main .cards>#setup.card{padding:0;border:1px solid var(--rule);border-radius:18px;background:var(--card);overflow:hidden}
.set-stage{position:relative;background:var(--bg);border-bottom:1px solid var(--rule-soft)}.set-stage .card-head{position:absolute;z-index:1;inset:18px 28px auto;margin:0;padding:0;border:0}.set-stage .flow{height:290px;margin:0}
.set-stage .flow canvas{-webkit-mask-image:linear-gradient(transparent 2%,#000 30%,#000 66%,transparent);mask-image:linear-gradient(transparent 2%,#000 30%,#000 66%,transparent)}
.set-stage .flow-core{width:58px;height:58px;border-radius:16px!important}.set-stage .flow-core svg{width:38px;height:38px}.set-stage .flow-core.waiting{background:var(--card-2);box-shadow:inset 0 0 0 1.5px var(--rule),0 6px 14px #0005!important}.set-stage .flow-core.waiting svg{width:25px;height:25px}.set-stage .flow-node>.logo{border-radius:16px!important}
.set-stage .next .flow-core.waiting{box-shadow:0 0 0 2px var(--blue),0 0 0 7px #2376ff40,0 6px 14px #0005!important}.set-stage .next .flow-core.waiting svg{fill:var(--ink)}
.set-stage .flow-node>span:last-child{top:calc(100% + 12px);padding:5px 11px;border-radius:10px;background:color-mix(in srgb,var(--bg) 78%,transparent);text-shadow:none;gap:2px}
.set-now{padding:26px 28px 28px}.set-now h3{font-size:19px;letter-spacing:-.025em}.set-now p{margin-top:6px;max-width:560px;color:var(--muted)}.set-now .do{display:flex;flex-wrap:wrap;align-items:center;gap:10px 16px;margin-top:18px}.set-now .swap{margin-top:16px}.set-now .waiting-for{display:inline-flex;align-items:center;gap:8px;color:var(--muted);font-size:13px}.mj-do{border:1px solid var(--rule);border-radius:14px;background:var(--card);overflow:hidden}.mj-top{display:flex;align-items:center;justify-content:space-between;gap:14px 20px;padding:20px}.mj-top .button{flex:none}.mj-say{display:grid;gap:4px;min-width:0}.mj-say strong{font-size:15px;font-weight:580}.mj-say small{color:var(--muted);font-size:13px}.mj-or{display:flex;align-items:center;justify-content:space-between;gap:6px 20px;min-height:44px;padding:0 20px;border-top:1px solid var(--rule-soft);background:var(--card-2);color:var(--muted);font-size:13px}.mj-or button.mj-cmd{display:inline-flex;align-items:center;gap:10px;min-height:44px;margin:0;padding:0;border:0;background:none;color:var(--ink);font-size:12.5px;cursor:pointer}.mj-cmd code{padding:0;border:0;background:none;font-size:12.5px;line-height:1}.mj-cmd svg.ph{width:14px;height:14px;fill:var(--muted);flex:none}.mj-cmd:hover svg.ph{fill:var(--ink)}.mj-cmd.done svg.ph{fill:var(--good)}.mj .note{margin:18px 2px 0}.mj-what{margin:32px 2px 10px}.mj-what h2{margin:0;font-size:15px;font-weight:580}.mj .mj-what .note{margin:4px 0 0}.mj-more>summary{padding:14px 2px;color:var(--muted);font-size:13px;cursor:pointer;list-style:none}.mj-more>summary::-webkit-details-marker{display:none}.mj-more>summary:hover{color:var(--ink)}.mj-more[open]>summary{display:none}
.mj-row{display:grid;grid-template-columns:minmax(0,1.3fr) minmax(0,1fr) 16px minmax(0,.8fr) 80px minmax(0,1.2fr);gap:14px;align-items:center;min-height:56px;padding:6px 2px;border-bottom:1px solid var(--rule-soft);font-size:13px}.mj-head{min-height:34px;color:var(--faint);font-size:12px}.mj-job strong{font-weight:550}.mj-job strong i{margin-left:7px;color:var(--faint);font-style:normal;font-weight:400;font-size:12px}.mj-job>small:last-child{display:block;color:var(--faint);font-size:12px}.mj-row code{padding:0;background:none;color:var(--muted);font-size:12.5px;overflow-wrap:anywhere}.mj-row code.was{color:var(--faint);text-decoration:line-through}.mj-to svg.ph{width:14px;height:14px;fill:var(--faint);display:block}.mj-on{display:flex;align-items:center;gap:8px}.mj-mark{display:grid;place-items:center;width:20px;height:20px;border-radius:6px;background:#2376ff;color:#fff;flex:none}.mj-mark svg{width:13px;height:13px;fill:#fff}.mj-took{color:var(--muted)}.mj-end{justify-self:end;text-align:right}.mj-end small{color:var(--muted);font-size:12px}.mj-file{grid-template-columns:minmax(0,1fr) auto}.mj-row.mj-file>.mj-job{display:flex;flex-direction:row;align-items:center;gap:10px}.mj-file .mj-job svg.ph{flex:none}.mj-file .mj-job strong{display:inline}.mj-file svg.ph{width:15px;height:15px;fill:var(--muted)}.mj .note a{color:inherit;text-decoration:underline;text-underline-offset:2px}.lt-menu .menu-pop .lt-find{width:100%;margin-bottom:4px}.lt-menu .menu-pop a[hidden]{display:none}@media (max-width:760px){.mj-top{flex-direction:column;align-items:flex-start}.mj-or{flex-wrap:wrap;padding:10px 20px 0}.mj-ask{padding-bottom:10px}.mj-ask .seg-links{margin:0 0 0 -11px}.mj-or button.mj-cmd{max-width:100%;text-align:left}.mj-head{display:none}.mj-row:not(.mj-file){grid-template-columns:minmax(0,1fr) auto;gap:4px 14px;padding:12px 2px}.mj-row .mj-to,.mj-row .mj-took,.mj-row .mj-on,.mj-row>.faint:not(:last-child){display:none}.mj-row:not(.mj-file)>code{grid-area:2/1}.mj-row:not(.mj-file)>.mj-end{grid-area:1/2;max-width:170px}.mj-or button.mj-cmd{min-height:36px}.mj-cmd code{font-size:11.5px;line-height:1.5}.mj-cmd code span{display:inline-block}.mj-or:last-child{padding-bottom:8px}.mj-file .faint{grid-column:1/-1}}
@media (min-width:900px){.set-now:has(>.swap){display:grid;grid-template-columns:minmax(0,1fr) minmax(0,460px);grid-template-rows:auto auto 1fr;column-gap:40px;align-items:start}.set-now>.swap{grid-column:2;margin:0;max-width:none;padding:18px 16px 18px 20px;border:1px solid var(--rule-soft);font-size:13.5px}.set-now>:not(.swap){grid-column:1}.set-now>.swap:nth-of-type(1){grid-row:1/4;align-self:center}.set-now>.swap+.swap{grid-row:4;margin-top:12px}}
@media (max-width:640px){.set-stage .flow{height:236px}.set-stage .card-head{inset-inline:22px}.set-now{padding:20px 22px 22px}.set-stage .flow-node>span:last-child{padding-inline:6px}}
.notice.plain{background:var(--card-2);color:var(--ink)}.notice.asks{background:var(--card);box-shadow:inset 0 0 0 1px var(--rule);color:var(--strong)}.notice.asks b{color:var(--ink);font-weight:550}.notice.asks .dot{background:#e3a93b}.notice.asks .dot.faint{background:var(--faint)}.notice.asks .button{margin-left:auto}.solo-foot button{padding:0;border:0;background:none;color:var(--faint);font:inherit;text-decoration:underline;text-underline-offset:3px;cursor:pointer}.solo-foot button:hover{color:var(--ink)}
.pick-more{border:1px solid var(--rule);border-radius:14px;background:var(--card)}.pick-more>.pick{border:0;background:none;list-style:none;cursor:pointer}.pick-more>.pick::-webkit-details-marker{display:none}.pick-more .pick-end svg{width:14px;height:14px;fill:var(--faint);transition:transform .15s}.pick-more[open] .pick-end svg{transform:rotate(90deg)}.pick-body{padding:2px 16px 18px 64px}.pick-body ol{margin:0 0 10px;padding-left:18px;display:grid;gap:5px}.pick-body .msg-cmd{margin:0 0 14px}.msg-cmd.as-it-is span::before{content:none}.msg-cmd span{min-width:0;overflow-wrap:anywhere}
@media (max-width:640px){.pick-body{padding-left:16px}}
/* A provider's sign-in from another computer */
.apart{max-width:640px;padding:22px 22px 24px}.apart .prompt-modal-instruction{font-size:13px}.apart .prompt-modal-do{margin:12px 0 0 44px}.apart .prompt-modal-instruction code{font:600 14px var(--mono);letter-spacing:.06em}.apart>.prompt-modal-instruction{margin-top:24px}.apart-field{display:flex;gap:8px}.apart-field input[type=text]{flex:1;min-width:0;height:36px;padding:0 11px;border:1px solid var(--rule);border-radius:8px;background:var(--card);color:var(--ink);font:13px var(--mono)}.apart-field .button{height:36px}.apart-waits{display:flex;align-items:center;gap:9px}
/* What whoever looks may not press (`asking::page` in the dashboard): it is there, and does not press. */
:is(.button,.icon-btn,input,select,textarea)[disabled][title^="Only an"],a[aria-disabled=true][title^="Only an"]{opacity:.5;cursor:default;box-shadow:none}a[aria-disabled=true][title^="Only an"]{text-decoration:none}[draggable=false] .grip{visibility:hidden}
/* Second pass against the handoff */
.button svg.ph{margin:0!important}.button.sm{gap:6px}.ov-tools .button{gap:6px;padding:0 9px;font-weight:500}
.rt-head{border-bottom:0!important;background:linear-gradient(var(--rule-soft),var(--rule-soft)) bottom center/calc(100% - 2*var(--bleed)) 1px no-repeat}
.rt-head>span:first-child{padding-left:22px}
.host-mark{display:inline-grid;place-items:center;width:15px;height:15px;flex:none;color:var(--ink)}.host-mark svg{width:14px;height:14px}
.host-tile{display:inline-grid;place-items:center;width:18px;height:18px;flex:none;border-radius:5px;background:var(--card-2);box-shadow:inset 0 0 0 1px var(--rule-soft);color:var(--ink)}.host-tile svg{width:12px;height:12px}.host-tile svg.ph{fill:currentColor}
.jl-row{padding-left:0!important;padding-right:0!important}.jl-wf small,.jl-wf span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;min-width:0}.jl-wf{min-width:0}
/* the job log: steps as separate bars, lines without a frame */
.log-steps{border:0!important;border-radius:0!important;overflow:visible!important;gap:5px!important}
.lines{background:none!important;font:12.5px/22px var(--mono)!important;padding:8px 0 10px!important}
.ll.ke{border-radius:4px;margin:0 4px;background:color-mix(in srgb,var(--bad) 16%,transparent)!important}
/* workflow setup */
.wf-two.setup{grid-template-columns:minmax(0,426fr) minmax(0,666fr)!important;gap:58px!important}
.wf-two.setup .wf-right>.wf-actions:first-child .sec-head,.wf-two.setup .wf-left .list-title{min-height:34px;margin:0}
.wf-actions{gap:14px}
.wf-mode .seg{height:30px;padding:2px;border-radius:9px}.wf-mode .seg label{height:24px;padding:0 12px;font-size:12.5px;border-radius:7px;display:inline-flex;align-items:center}
.marks .logo{width:18px!important;height:18px!important;border-radius:5px!important;margin:0!important}.marks{gap:4px}
/* provider page */
.prov-bar .page-title{font-size:24px}.prov-bar{gap:8px;align-items:center}
.prov-acct .qsec,.prov-acct .qsec>summary{padding-left:0!important;padding-right:0!important}
.prov-acct .qsec-open,.set-page .qsec-open{display:inline-flex;align-items:center;height:28px;padding:0 10px;border-radius:8px;background:var(--card);box-shadow:inset 0 0 0 1px var(--stroke,var(--rule));color:var(--ink);font-size:12.5px;font-weight:500}
.prov-acct .qsec-open:hover,.set-page .qsec-open:hover{background:var(--card-2)}
.prov-acct .qsec.flat,.set-page .qsec.flat{display:flex;flex-direction:column;align-items:flex-start;justify-content:center;gap:2px}
.prov-acct .qsec.flat .qsec-val,.set-page .qsec.flat .qsec-val{font-size:12px;color:var(--muted);font-weight:400}
.prov-acct .button.danger{color:var(--ink)!important;background:var(--card)!important;box-shadow:inset 0 0 0 1px var(--stroke,var(--rule))!important}
.prov-runs .rt-head{display:none!important}
.prov-runs .rec-row>.c-repo,.prov-runs .rec-row>.c-cost{display:none!important}
.prov-runs .rt{--cols:minmax(0,1.6fr) minmax(0,1fr) minmax(76px,.8fr) minmax(110px,1fr) 74px 82px!important}
@media (max-width:640px){.prov-runs .rt{--cols:minmax(0,1fr) auto 64px!important}}
/* Releases: their permission mark and tags at the row's end; what each first asked for, above its changes; none matching. */
.rel-tags{display:inline-flex;align-items:center;gap:8px;justify-self:end}.rel-perm{display:inline-flex;color:var(--muted)}.rel-perm svg{width:16px;height:16px;fill:currentColor}
.rel-grants{display:grid;gap:8px;padding:2px 14px 12px 30px}.rel-grant{display:flex;gap:10px;align-items:flex-start;font-size:13px;color:var(--muted);line-height:1.45}.rel-grant strong{color:var(--ink);font-weight:550}.rel-grant .logo{flex:none;margin-top:2px}
.rels-none{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:16px 8px;color:var(--muted);font-size:13.5px}.rels-none[hidden]{display:none}
.chg-page .sec-tools{flex-wrap:wrap;justify-content:flex-end}
@media (max-width:640px){.rel>summary .rel-tags{display:none}.rel-grants{padding:0 14px 12px 30px}}
/* A run's number at GitHub (#N): beside its name, quieter. */
.run-no{color:var(--muted);font-weight:450;font-variant-numeric:tabular-nums;margin-left:6px;white-space:nowrap}.rec-row>span>.run-no{flex:none}.title-line .run-no{font-size:22px;margin-left:0}
/* A job's tests, in its log's place. */
.log-tests{padding:4px 16px 16px}[data-log-tests] .ic-tests,[data-log-tests] .ic-log{display:inline-flex}[data-log-tests] [hidden]{display:none}.log-tests[hidden],.log-steps[hidden]{display:none}.t-none{padding:18px 4px;color:var(--muted);font-size:13.5px}
.t-totals{display:flex;flex-wrap:wrap;align-items:center;gap:6px 14px;padding:10px 4px 12px;font-size:13.5px;color:var(--muted);border-bottom:1px solid var(--rule-soft)}.t-totals strong{color:var(--ink);font-weight:580}
.t-passed{color:var(--good,#1f9d55)}.t-failed{color:var(--bad,#d93636)}
.t-fail{padding:12px 4px;border-bottom:1px solid var(--rule-soft);font-size:13.5px;overflow-wrap:anywhere}.t-fail strong{font-weight:580}.t-fail pre{margin:8px 0 0;padding:10px 12px;border-radius:8px;background:var(--card-2);font:12px/1.5 var(--mono,ui-monospace,monospace);white-space:pre-wrap;overflow-wrap:anywhere;color:var(--ink)}
/* A dialog is never wider than itself: its column holds to its width, its buttons wrap, a long name breaks. */
.dlg-body{grid-template-columns:minmax(0,1fr);overflow-wrap:anywhere}.dlg-foot{flex-wrap:wrap}
/* On a phone every control is at least 24 px each way, as WCAG 2.5.8 asks of a tap target. */
@media (max-width:640px){.jobs-pill>summary{min-height:28px;padding:4px 9px 4px 8px}details.more>summary,.secret-form details>summary{padding:5px 0}.lcopy{flex:none;min-width:28px;min-height:28px}}
/* usage */
.u-tile{padding:14px 16px!important;gap:6px!important}.u-tile strong,.u-tile .u-val{font-size:24px}
.uc-bar,.uc-field i,.uc-field span{border-radius:3px 3px 0 0}
.ub-row{padding-left:0!important;padding-right:0!important}
/* settings, in the design's sections */
.set-page .card{background:none!important;border:0!important;box-shadow:none!important;padding:0!important;margin:0!important}
.set-page .card-head{display:flex;align-items:center;gap:10px;margin:30px 0 0;padding:0 0 12px;border-bottom:1px solid var(--rule-soft)}
.set-page .card-head h2,.set-page .sec-head h2{font-size:18px;font-weight:600;margin:0}
.set-page .card-head .card-sub,.set-page .card-head .sub{display:none}
.set-page .card-head>.button,.set-page .card-head>form,.set-page .card-head>details{margin-left:auto}
.set-page>.card:first-child .card-head,.set-page>.set-h.top{margin-top:24px}
.set-h{padding-bottom:12px;border-bottom:1px solid var(--rule-soft);margin-bottom:0!important}
.set-page .limits,.set-page .qsecs{padding:0!important;margin:0!important;gap:0!important}
.set-page .limit,.set-page .qsec,.set-page .qsec>summary,.set-page .default-machine{padding-left:0!important;padding-right:0!important}
.set-page .limit,.set-page .qsec{min-height:66px;border-bottom:1px solid var(--rule-soft);border-top:0!important;border-radius:0!important;background:none!important}
.set-page .qsec>summary{min-height:66px}
.set-page .qsec:has(>summary){min-height:0}
.set-page .default-machine{min-height:66px!important}
.set-page .limit-text small,.set-page .qsec-main small,.set-page .dm-main small{font-size:12px;color:var(--muted)}
/* code hosts */
.hosts .host-row{min-height:66px;padding:14px 0}@media (max-width:640px){.hosts .host-row{flex-wrap:wrap}.hosts .host-row>.host-main{flex:1 1 100%}.hosts .host-row>.pick-end{margin-left:0;flex-wrap:wrap}}.host-main{display:grid;gap:3px;min-width:0}.host-main .rchips{display:flex;gap:6px;margin-top:4px;flex-wrap:wrap}
.hosts .sec-head{display:flex;align-items:center;gap:8px;margin:30px 0 0;padding-bottom:12px;border-bottom:1px solid var(--rule-soft)}
.hosts .few{margin-top:14px}.hosts .rrs{display:grid}.hosts .rr{min-height:60px;border-bottom:1px solid var(--rule-soft);padding:0!important}
.hosts>.note{margin-top:12px}
.prov-acct .qsec.flat,.set-page .qsec.flat{flex-direction:row;align-items:center;justify-content:space-between}
.prov-acct .qsec.flat:has(.qsec-val),.set-page .qsec.flat:has(.qsec-val){flex-direction:column;align-items:flex-start;justify-content:center}
@media (max-width:640px){.prov-acct .qsec.flat:has(>.qsec-use){display:grid;gap:9px;justify-content:stretch;align-items:stretch}
.set-row:not(.who,.elig,.host-row,.gp-row){flex-wrap:wrap;row-gap:10px;padding:10px 0}.set-row:not(.who,.elig,.host-row,.gp-row)>span:first-child{flex:1 1 200px;min-width:0}.set-row:not(.who,.elig,.host-row,.gp-row)>.pick-end{margin-left:0;max-width:100%;flex-wrap:wrap}}
.prov-acct .qsec{border-radius:0!important;border-left:0!important;border-right:0!important;border-top:0!important;border-bottom:1px solid var(--rule-soft)!important;background:none!important}
.host-main .rchips{margin-left:0!important;padding-left:0!important}
.set-page .sub-h{font-size:18px;font-weight:600;margin:30px 0 0;padding-bottom:12px;border-bottom:1px solid var(--rule-soft)}
.set-page .sub-h+.note{display:none}
.host-mark svg.ph{width:15px;height:15px;fill:var(--muted)!important}
.set-page .dm-card{gap:0}
.set-page .dm-card .default-machine+.default-machine{margin-top:0;padding-top:10px;border-top:0}
.agent-switch{gap:7px}
.agent-switch .agent-marks .jmark{background:var(--card-2,#1a1a1c)}
.set-page .default-machine{border-radius:0!important}
.rel .rel-date{font-family:inherit!important;font-variant-numeric:tabular-nums}
.rel .rel-do{display:flex;gap:8px;margin:4px 0 4px 94px;flex-wrap:wrap}
.rel .rel-do .button svg.ph{width:12px;height:12px}
.plane-hero .pick-end form{margin:0}
.plane-hero .pick-end{gap:16px}
.set-page .list-head.set-head{padding-bottom:12px;border-bottom:1px solid var(--rule-soft)}
@media (max-width:980px){.wf-two.setup{grid-template-columns:minmax(0,1fr)!important;gap:28px!important}.wf-two.setup>*{min-width:0}.wf-two.setup pre,.wf-two.setup .code-lines{overflow-x:auto}}
@media (max-width:640px){
.set-page .default-machine{flex-wrap:wrap;row-gap:8px}
.set-page .default-machine .dm-main{flex:1 1 0;min-width:0}
.set-page .default-machine .dm-spec{order:3;flex:1 1 100%;flex-wrap:wrap;justify-content:flex-start}
.set-page .qsec.flat{flex-wrap:wrap;row-gap:8px}
.set-page .qsec.flat .qsec-main{flex:1 1 100%;min-width:0}
.set-page .qsec.flat .limit-do{flex:1 1 100%;justify-content:space-between;min-width:0}
.list-head{flex-wrap:wrap;row-gap:10px}
.list-head .list-tools{flex-wrap:wrap;row-gap:8px;margin-left:0}.set-page .set-head .list-tools{margin-left:auto}
.bar .pick-end{flex-wrap:wrap;justify-content:flex-end;row-gap:8px}
}
@media (max-width:980px){.prov-strip>div:last-child{text-align:left}}
@media (max-width:640px){
.route-list .step-top .step-est{display:none!important}
.route-list .step-top{grid-template-columns:18px 22px minmax(0,1fr) auto 28px!important}
.route-foot{flex-wrap:wrap;row-gap:8px}
.route-foot>*{white-space:nowrap}
}
/* Motion, as the design's motion.css: colors ~140 ms, popovers and entry 155–220 ms, press 65 ms. */
.thumbed{position:relative;isolation:isolate}
.thumbed>.seg-thumb{position:absolute;z-index:-1;pointer-events:none;transition:left .21s cubic-bezier(.2,.85,.23,1),width .21s cubic-bezier(.2,.85,.23,1),background-color .14s,box-shadow .14s}
.thumbed>a.on,.thumbed>a[aria-current="true"],.thumbed>input:checked+label,.thumbed>label:has(input:checked){background:transparent!important;box-shadow:none!important}
@media (prefers-reduced-motion:no-preference){
.button,.icon-btn,.seg>a,.seg>label,.seg-links>a,.seg-any>label,.menu>summary,.menu-pop a,.menu-pop button,.crumb,.side .nav a,.q-copy{transition:background-color .14s,color .14s,border-color .14s,box-shadow .14s,opacity .14s,scale .16s cubic-bezier(.15,.83,.3,1)}
.button:active,.icon-btn:active,.seg>a:active,.seg>label:active,.seg-links>a:active,.seg-any>label:active,.menu>summary.button:active,.crumb:active{scale:.963;transition-duration:65ms}
.wf-row,.rp-row,.set-row,.rel>summary,.rec>summary,.jrec>summary,.qsec>summary,.svc-row,.used-row,.jl-row,.pool.step,.rt a,.tbl-row,.default-machine{transition:background-color .14s,box-shadow .14s}
svg.ph[data-i=ArrowRight],svg.ph[data-i=ArrowLeft],svg.ph[data-i=ArrowUpRight],svg.ph[data-i=CaretRight]{transition:translate .18s cubic-bezier(.2,.8,.2,1),rotate .2s cubic-bezier(.2,.8,.2,1)}
a:is(:hover,:focus-visible) svg.ph[data-i=ArrowRight],button:is(:hover,:focus-visible) svg.ph[data-i=ArrowRight]{translate:2px 0}
a:is(:hover,:focus-visible) svg.ph[data-i=ArrowLeft]{translate:-2px 0}
a:is(:hover,:focus-visible) svg.ph[data-i=ArrowUpRight]{translate:1px -1px}
details.menu[open]>.menu-pop,details[open]>.menu-pop{animation:sc-float-in 155ms cubic-bezier(.18,.86,.27,1)}
dialog[open]{animation:sc-float-in 160ms cubic-bezier(.18,.86,.27,1)}
dialog[open]::backdrop{animation:sc-fade-0 .16s ease-out}
.main.enter>*{animation:sc-fade-in .17s ease-out}
.main.enter .page-title,.main.enter .title-line,.main.enter .plane-hero{animation:sc-float-in .22s cubic-bezier(.15,.84,.28,1)}
.empty-state .tile{animation:sc-float-in .22s cubic-bezier(.15,.84,.28,1)}
.toggle-look i,.toggle-look{transition:background-color .16s,translate .2s cubic-bezier(.2,.85,.23,1),left .2s cubic-bezier(.2,.85,.23,1)}
}
@supports selector(::details-content){@media (prefers-reduced-motion:no-preference){
details.rel,details.rec,details.jrec,details.qsec,details.more{interpolate-size:allow-keywords}
details.rel::details-content,details.rec::details-content,details.jrec::details-content,details.qsec::details-content,details.more::details-content{height:0;overflow:clip;transition:height .22s cubic-bezier(.2,.8,.2,1),content-visibility .22s allow-discrete}
details.rel[open]::details-content,details.rec[open]::details-content,details.jrec[open]::details-content,details.qsec[open]::details-content,details.more[open]::details-content{height:auto}
}}
@media (prefers-reduced-motion:reduce){.thumbed>.seg-thumb{transition:none}}
@keyframes sc-float-in{from{opacity:0;translate:0 4px}to{opacity:1;translate:0 0}}
@keyframes sc-fade-in{from{opacity:.42}to{opacity:1}}
@keyframes sc-fade-0{from{opacity:0}to{opacity:1}}
/* Changelog: a narrower column in the page's middle, as the design's Updates. */
.chg-page{max-width:1010px;margin-inline:auto}
.ub-note{margin:-4px 0 8px;font-size:12.5px}
.slots.meter.open{background:var(--rule-soft,var(--rule))}
.seg-measure>*,.seg-measure>label,.seg-measure>a{transition:none!important}
/* Route hero in light: the nodes stay dark tiles, as the design's; labels without the dark glow. */
@media (prefers-color-scheme:light){
.flow-node>.logo{box-shadow:inset 0 1px 2px #ffffff30,inset 0 -3px 5px #0006,0 6px 14px #0000002e,0 0 18px #0049ff40!important}
.flow-node>.logo:not([data-p=machine]) path[fill="var(--ink)"]{fill:#fff}
.flow-node>span:last-child{text-shadow:0 0 6px #fff,0 0 2px #fff}
.flow-core{box-shadow:inset 0 1px 3px #ffffff40,inset 0 -3px 5px #0004,0 6px 14px #0049ff40,0 0 20px #0049ff55!important}
}
/* Provider logos as the design's app tiles, in either theme: a mark on a dark tile (Modal's dark green), your own
   computers on a light one. */
.logo:is([data-p=cloudflare],[data-p=github],[data-p=gitlab],[data-p=modal]){background:#27272a;box-shadow:inset 0 1px 2px #ffffff38,inset 0 0 0 .5px #ffffff12,0 1px 2px #0008}
.logo[data-p=modal]{background:#17251a}
@media (prefers-color-scheme:light){.logo[data-p=github] img{filter:invert(1) hue-rotate(180deg)}}
.logo[data-p=machine]{background:#f2f2f1!important;box-shadow:inset 0 -2px 3px #0003,0 1px 2px #0009}
.logo[data-p=machine] path{fill:#1d1d1f}
/* Phone: Usage's breakdown as name, jobs, cost; the changelog's releases without their indent. */
@media (max-width:1000px){
.ub-row{grid-template-columns:minmax(0,1fr) 50px 80px 16px!important;gap:12px}
.ub-row>.ub-share,.ub-row>.fig:nth-of-type(4),.ub-row>.fig:nth-of-type(5){display:none!important}
.ub-row>.fig:nth-of-type(3){display:block!important}
}
@media (max-width:640px){
.rel>summary{grid-template-columns:56px minmax(0,1fr) 16px!important;gap:10px}
.rel>summary .pill,.rel>summary .lim,.rel>summary .rel-date{display:none!important}
.rel ul{padding:2px 14px 14px 32px!important}
.rel .rel-do{margin:4px 14px 12px!important}
.chg-page .plane-hero{flex-wrap:wrap}
}
@media (max-width:640px){.jl-head>span:nth-child(2),.jl-head>span:nth-child(3){display:none}}
@media (max-width:1000px){.ub-row.ub-cols>span:nth-child(2){display:none!important}}.provs .pn.more{display:block;min-width:0;overflow:hidden;text-overflow:ellipsis}@media (max-width:1000px){.provs:has(.pn.more) .pm{display:none}}
.log-steps{grid-template-columns:minmax(0,1fr)}
@media (max-width:640px){
.stats{grid-template-columns:repeat(2,minmax(0,1fr));row-gap:14px}.stats>.stat:nth-child(odd){padding-left:0;border-left:0}
.sec-head>.sec-tools{display:flex;align-items:center;gap:8px;width:100%;min-width:0}.sec-tools>.find{flex:1;min-width:0}.sec-tools>.find input{width:100%;min-width:0}
.jrow,.jrec>summary.jrow{grid-template-columns:minmax(0,1fr) 92px 64px!important}
.jrow>.tl-bar,.jrow-head>.tl-bar,.jrow>.tl-head{display:none!important}
}
@media (max-width:640px){.jrow>.tl-scale{display:none!important}}
.say{display:flex;align-items:center;gap:12px;min-width:0;font-size:12.5px;line-height:1.5;color:var(--muted)}.say>svg.ph{flex:none;width:17px;height:17px;color:var(--faint)}.say.warn>svg.ph{color:var(--open)}.say>span{flex:1;min-width:0;overflow-wrap:anywhere}.say b{display:block;color:var(--ink);font-weight:550;font-size:13px}.say code,.lead code,.fix code{font-size:.94em}.say>.button{flex:none}
.route-list .say{padding:0 12px 13px 53px;cursor:default}.route-list .say>svg.ph{margin-left:0}.pc-sec>.say{padding:12px 4px 12px 14px;border-bottom:1px solid var(--rule-soft)}
.say.box{padding:13px 16px;border:1px solid var(--rule);border-radius:12px;background:var(--card);margin-bottom:16px}.say.box.went{margin-top:16px}.say.box.warn{background:var(--open-soft);border-color:transparent}
.avail.amb{color:var(--open-ink)}.avail.amb::before{background:var(--open)}.avail.soon{color:var(--blue)}.avail.none{color:var(--muted)}
.lead{max-width:660px;margin:0 0 22px;font-size:14px;line-height:1.6;color:var(--muted)}.fixes{max-width:800px;border-top:1px solid var(--rule)}.fix{display:flex;align-items:center;gap:20px;padding:18px 0;border-bottom:1px solid var(--rule)}.fix>span{flex:1;min-width:0;font-size:13.5px;line-height:1.55;color:var(--muted)}.fix b{display:block;margin-bottom:3px;color:var(--ink);font-size:14.5px;font-weight:600}.fix .button{flex:none}.fix-tag{display:inline-block;margin-left:9px;padding:1px 8px;border-radius:7px;background:color-mix(in srgb,var(--blue) 13%,transparent);color:var(--blue);font-size:11.5px;font-style:normal;font-weight:550;vertical-align:1px}
@media (max-width:640px){.say,.fix{flex-wrap:wrap}.say>.button{margin-left:29px}.route-list .say{padding-left:14px}.fix>span{flex-basis:100%}}"#;

/// Follows the system's light or dark, also when it changes while the page is open.
const THEME: &str = r#"<script>(function(){var m=matchMedia('(prefers-color-scheme: dark)');function f(){document.documentElement.dataset.theme=m.matches?'dark':'light'}f();if(m.addEventListener)m.addEventListener('change',f)})();</script>"#;

/// A full page with the shared look; `body` is placed as is.
/// SuperCI's mark, as a path in a box of 24 by 24.
#[macro_export]
macro_rules! mark_path { () => { "M4.31 12.77L4.58 12.25L4.56 11.66L4.40 11.34L3.58 10.29L3.10 9.39L2.72 8.33L2.51 7.12L2.51 5.99L2.69 4.85L3.16 3.56L3.52 3.18L4.53 2.79L5.54 2.56L6.65 2.48L7.69 2.58L8.65 2.81L9.52 3.15L10.48 3.71L11.42 4.45L11.97 4.61L12.56 4.46L13.62 3.64L14.61 3.10L15.56 2.75L16.65 2.53L17.89 2.50L19.04 2.67L20.42 3.15L20.82 3.52L21.21 4.53L21.44 5.54L21.52 6.65L21.42 7.69L21.19 8.65L20.85 9.52L20.29 10.48L19.55 11.42L19.39 11.97L19.54 12.56L20.36 13.62L20.90 14.61L21.28 15.65L21.47 16.65L21.51 17.81L21.33 19.04L20.85 20.42L20.48 20.82L19.47 21.21L18.46 21.44L17.35 21.52L16.31 21.42L15.35 21.19L14.50 20.86L13.60 20.34L12.58 19.55L11.99 19.39L11.42 19.55L10.40 20.34L9.50 20.86L8.57 21.21L7.69 21.42L6.65 21.52L5.54 21.44L4.53 21.21L3.56 20.84L3.16 20.44L2.69 19.15L2.51 18.01L2.52 16.79L2.72 15.67L3.10 14.61L3.64 13.62L4.31 12.77Z" } }

/// The icon a browser shows on a page's tab: SuperCI's mark, white on a dark tile (as superci.dev has it). The
/// dashboard puts the picture of the workspace's organization in its place when it has one.
const ICON: &str = concat!(r#"<link rel="icon" id="icon" type="image/svg+xml" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='8' fill='%2310141c'/%3E%3Cpath fill='%23fff' transform='translate(4 4)' d='"#, mark_path!(), r#"'/%3E%3C/svg%3E">"#);

/// Inter (latin, variable weight; SIL Open Font License, `fonts/Inter-LICENSE.txt`), carried in the program so pages
/// load no font from elsewhere.
fn font_face() -> &'static str {
    static FACE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FACE.get_or_init(|| {
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode(include_bytes!("fonts/inter-latin.woff2"));
        format!("@font-face{{font-family:\"Inter Variable\";font-style:normal;font-display:swap;font-weight:100 900;src:url(data:font/woff2;base64,{data}) format(\"woff2\");unicode-range:U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD}}")
    })
}

pub fn document(status: u16, title: &str, body: &str, refresh_secs: Option<u32>) -> Response {
    let refresh = refresh_secs.map(|s| format!(r#"<meta http-equiv="refresh" content="{s}">"#)).unwrap_or_default();
    let page = format!(r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">{refresh}<title>{}</title>{ICON}{THEME}<style>{}{STYLE}{LOOK}</style></head><body>{body}</body></html>"#, esc(title), font_face());
    Response::new(status, "text/html; charset=utf-8", page).with_header("x-frame-options", "DENY").with_header("referrer-policy", "no-referrer")
}

pub fn html(status: u16, title: &str, body: &str) -> Response {
    html_refreshing(status, title, body, None)
}

pub fn html_refreshing(status: u16, title: &str, body: &str, refresh_secs: Option<u32>) -> Response {
    document(status, title, &format!(r#"<main class="plain">{body}</main>"#), refresh_secs)
}

/// A page that says one thing: what happened and what to do, with the way back to the dashboard.
pub fn message(status: u16, heading: &str, text: &str) -> Response {
    message_with(status, heading, text, r#"<a class="button secondary" href="/">Back to the dashboard</a>"#)
}

/// A page that says one thing, with its own way on (`action`: buttons, or a command to copy).
/// (`text` is HTML.)
pub fn message_with(status: u16, heading: &str, text: &str, action: &str) -> Response {
    html(status, "SuperCI", &format!(r#"<section class="msg"><span class="plane-mark msg-mark"><svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="{}"/></svg></span><h1>{}</h1><p class="msg-text">{text}</p><div class="msg-do">{action}</div></section>"#, mark_path!(), esc(heading)))
}

/// The page that posts the manifest to GitHub (GitHub requires a form POST from the browser).
pub fn manifest_form(target: &str, manifest: &serde_json::Value) -> Response {
    html(200, "Creating the GitHub App", &format!(r#"<h1>Creating your GitHub App…</h1><p class="note">GitHub will ask you to confirm its name, then create it.</p>
<form id="f" method="post" action="{}" style="display:block;margin-top:18px"><input type="hidden" name="manifest" value="{}"><button class="button">Continue to GitHub</button></form>
<script>document.getElementById('f').submit()</script>"#, esc(target), esc(&manifest.to_string())))
}

/// An AWS region by its names: its id, its name as AWS's console writes it, its short name, and the regions to fall
/// back to from it, nearest first (when it has no spot capacity left). Which regions an account has is AWS's to say
/// (see `aws::regions`); this only names them, and a region missing here still works, called by its id.
pub struct Region { pub id: &'static str, pub name: &'static str, pub short: &'static str, pub nearby: &'static [&'static str] }

/// Every region of AWS's commercial partition, by continent: the order regions are offered in.
pub const AWS_REGIONS: [Region; 34] = [
    Region { id: "us-east-1", name: "US East (N. Virginia)", short: "N. Virginia", nearby: &["us-east-2", "us-west-2"] },
    Region { id: "us-east-2", name: "US East (Ohio)", short: "Ohio", nearby: &["us-east-1", "us-west-2"] },
    Region { id: "us-west-1", name: "US West (N. California)", short: "N. California", nearby: &["us-west-2", "us-east-2"] },
    Region { id: "us-west-2", name: "US West (Oregon)", short: "Oregon", nearby: &["us-east-2", "us-east-1"] },
    Region { id: "ca-central-1", name: "Canada (Central)", short: "Canada", nearby: &["us-east-1", "us-east-2"] },
    Region { id: "ca-west-1", name: "Canada West (Calgary)", short: "Calgary", nearby: &["us-west-2", "ca-central-1"] },
    Region { id: "mx-central-1", name: "Mexico (Central)", short: "Mexico", nearby: &["us-east-2", "us-west-2"] },
    Region { id: "sa-east-1", name: "South America (Sao Paulo)", short: "Sao Paulo", nearby: &["us-east-1", "us-east-2"] },
    Region { id: "eu-west-1", name: "Europe (Ireland)", short: "Ireland", nearby: &["eu-west-2", "eu-central-1"] },
    Region { id: "eu-west-2", name: "Europe (London)", short: "London", nearby: &["eu-west-1", "eu-central-1"] },
    Region { id: "eu-west-3", name: "Europe (Paris)", short: "Paris", nearby: &["eu-west-2", "eu-central-1"] },
    Region { id: "eu-central-1", name: "Europe (Frankfurt)", short: "Frankfurt", nearby: &["eu-west-1", "eu-north-1"] },
    Region { id: "eu-central-2", name: "Europe (Zurich)", short: "Zurich", nearby: &["eu-central-1", "eu-west-2"] },
    Region { id: "eu-north-1", name: "Europe (Stockholm)", short: "Stockholm", nearby: &["eu-central-1", "eu-west-1"] },
    Region { id: "eu-south-1", name: "Europe (Milan)", short: "Milan", nearby: &["eu-central-1", "eu-west-1"] },
    Region { id: "eu-south-2", name: "Europe (Spain)", short: "Spain", nearby: &["eu-west-1", "eu-central-1"] },
    Region { id: "il-central-1", name: "Israel (Tel Aviv)", short: "Tel Aviv", nearby: &["eu-central-1", "eu-west-1"] },
    Region { id: "me-south-1", name: "Middle East (Bahrain)", short: "Bahrain", nearby: &["ap-south-1", "eu-central-1"] },
    Region { id: "me-central-1", name: "Middle East (UAE)", short: "UAE", nearby: &["ap-south-1", "eu-central-1"] },
    Region { id: "af-south-1", name: "Africa (Cape Town)", short: "Cape Town", nearby: &["eu-west-1", "eu-central-1"] },
    Region { id: "ap-south-1", name: "Asia Pacific (Mumbai)", short: "Mumbai", nearby: &["ap-southeast-1"] },
    Region { id: "ap-south-2", name: "Asia Pacific (Hyderabad)", short: "Hyderabad", nearby: &["ap-south-1", "ap-southeast-1"] },
    Region { id: "ap-northeast-1", name: "Asia Pacific (Tokyo)", short: "Tokyo", nearby: &["ap-southeast-1"] },
    Region { id: "ap-northeast-2", name: "Asia Pacific (Seoul)", short: "Seoul", nearby: &["ap-northeast-1", "ap-southeast-1"] },
    Region { id: "ap-northeast-3", name: "Asia Pacific (Osaka)", short: "Osaka", nearby: &["ap-northeast-1", "ap-southeast-1"] },
    Region { id: "ap-east-1", name: "Asia Pacific (Hong Kong)", short: "Hong Kong", nearby: &["ap-southeast-1", "ap-northeast-1"] },
    Region { id: "ap-east-2", name: "Asia Pacific (Taipei)", short: "Taipei", nearby: &["ap-northeast-1", "ap-southeast-1"] },
    Region { id: "ap-southeast-1", name: "Asia Pacific (Singapore)", short: "Singapore", nearby: &["ap-northeast-1", "ap-southeast-2"] },
    Region { id: "ap-southeast-2", name: "Asia Pacific (Sydney)", short: "Sydney", nearby: &["ap-southeast-1"] },
    Region { id: "ap-southeast-3", name: "Asia Pacific (Jakarta)", short: "Jakarta", nearby: &["ap-southeast-1", "ap-southeast-2"] },
    Region { id: "ap-southeast-4", name: "Asia Pacific (Melbourne)", short: "Melbourne", nearby: &["ap-southeast-2", "ap-southeast-1"] },
    Region { id: "ap-southeast-5", name: "Asia Pacific (Malaysia)", short: "Malaysia", nearby: &["ap-southeast-1", "ap-south-1"] },
    Region { id: "ap-southeast-6", name: "Asia Pacific (New Zealand)", short: "New Zealand", nearby: &["ap-southeast-2", "ap-southeast-1"] },
    Region { id: "ap-southeast-7", name: "Asia Pacific (Thailand)", short: "Thailand", nearby: &["ap-southeast-1", "ap-south-1"] },
];

/// The regions offered where an account's own are not known (no sign-in yet, or AWS would not list them): ones every
/// account has turned on, so a region to fall back to is always one of these.
pub const REGIONS: [&str; 12] = ["us-east-1", "us-east-2", "us-west-2", "ca-central-1", "eu-west-1", "eu-west-2", "eu-central-1", "eu-north-1", "ap-south-1", "ap-northeast-1", "ap-southeast-1", "ap-southeast-2"];

fn aws_region(id: &str) -> Option<&'static Region> { AWS_REGIONS.iter().find(|r| r.id == id) }

/// A region's name as AWS's console writes it (one not named here: its id).
pub fn region_name(region: &str) -> &str { aws_region(region).map_or(region, |r| r.name) }

/// A region with its name, as pickers show it: "US East (N. Virginia) · us-east-1", with `between` between them (one
/// not named here: its id, once).
pub fn region_said(region: &str, between: &str) -> String { aws_region(region).map_or_else(|| region.to_string(), |r| format!("{}{between}{region}", r.name)) }

/// A region's short name: "N. Virginia" for us-east-1 (one not named here: its id).
pub fn region_short(region: &str) -> String { aws_region(region).map_or(region, |r| r.short).to_string() }

/// The regions to fall back to from one, nearest first (when it has no spot capacity left).
pub fn nearby_regions(region: &str) -> &'static [&'static str] { aws_region(region).map_or(&[], |r| r.nearby) }

/// Regions put in the order they are offered in: by continent as `AWS_REGIONS` has them, then any not named there.
pub fn sort_regions(regions: &mut [String]) { regions.sort_by_cached_key(|r| (AWS_REGIONS.iter().position(|x| x.id == r).unwrap_or(usize::MAX), r.clone())) }

#[cfg(test)]
mod tests {
    /// A page that says one thing: its heading, its text, and the way back to the dashboard, or its own way on.
    #[test]
    fn a_message_says_its_heading_its_text_and_the_way_on() {
        let page = message(404, "No such page", "Run `superci dashboard` again.").body_text();
        assert!(page.contains("<h1>No such page</h1>") && page.contains("Run `superci dashboard` again.") && page.contains(r#"href="/">Back to the dashboard</a>"#) && page.contains("msg-mark"), "{page}");
        let other = message_with(409, "Other", "a b", "<b>on</b>");
        assert!(other.status == 409 && other.body_text().contains("<b>on</b>") && !other.body_text().contains("Back to the dashboard"));
    }

    use super::*;

    /// Inter is carried in every page, whole: the font file itself, as its own bytes in base64, in the page's style.
    #[test]
    fn a_page_carries_inter_whole() {
        use base64::Engine;
        let face = font_face();
        let data = base64::engine::general_purpose::STANDARD.encode(include_bytes!("fonts/inter-latin.woff2"));
        assert!(face.starts_with(r#"@font-face{font-family:"Inter Variable";font-style:normal;font-display:swap;font-weight:100 900;src:url(data:font/woff2;base64,"#), "{}", &face[..200]);
        assert!(face.contains(&format!("base64,{data}) format(\"woff2\")")) && data.starts_with("d09GMg"));
        assert!(document(200, "T", "b", None).body_text().contains(&format!("<style>{face}")));
    }

    #[test]
    fn escaping() {
        assert_eq!(esc(r#"<a href="x">&'"#), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;");
    }

    #[test]
    fn every_region_has_its_names_and_falls_back_only_to_regions_every_account_has() {
        for r in &AWS_REGIONS {
            assert_eq!((region_name(r.id), region_short(r.id), nearby_regions(r.id)), (r.name, r.short.to_string(), r.nearby));
            assert!(r.name.contains(r.short) || r.short == "Canada", "{}", r.id);
            assert!(!r.nearby.is_empty() && r.nearby.iter().all(|n| REGIONS.contains(n) && *n != r.id), "{}", r.id);
            assert_eq!(AWS_REGIONS.iter().filter(|x| x.id == r.id).count(), 1, "{}", r.id);
        }
        // (The ones offered without the account's own list are named, in the order they are offered in.)
        assert!(REGIONS.iter().all(|r| aws_region(r).is_some()));
        let mut offered: Vec<String> = REGIONS.iter().map(|r| r.to_string()).collect();
        sort_regions(&mut offered);
        assert_eq!(offered, REGIONS);
        assert_eq!((region_name("us-east-1"), region_short("eu-north-1"), nearby_regions("ap-south-1")), ("US East (N. Virginia)", "Stockholm".to_string(), &["ap-southeast-1"][..]));
        assert_eq!((region_name("eu-south-2"), region_short("eu-south-2"), nearby_regions("eu-south-2")), ("Europe (Spain)", "Spain".to_string(), &["eu-west-1", "eu-central-1"][..]));
        // A region AWS opens after this was written is called by its id, and put after the ones named.
        assert_eq!((region_name("mars-1"), region_short("mars-1"), nearby_regions("mars-1")), ("mars-1", "mars-1".to_string(), &[][..]));
        assert_eq!((region_said("eu-south-2", " · "), region_said("mars-1", " · ")), ("Europe (Spain) · eu-south-2".to_string(), "mars-1".to_string()));
        let mut listed = vec!["mars-1".to_string(), "eu-south-2".into(), "us-east-1".into(), "eu-west-1".into()];
        sort_regions(&mut listed);
        assert_eq!(listed, ["us-east-1", "eu-west-1", "eu-south-2", "mars-1"]);
    }
}
