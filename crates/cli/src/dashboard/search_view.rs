//! Search (⌘K): what a page can be found by, carried with each page as data (`index`), and the dialog that finds it
//! (`dialog`, in the side rail, with `SEARCH_JS`): pages, queues, providers, the latest runs and jobs.

use super::*;
use superci_core::icons::icon;

/// The pages, as the side rail names them.
const PAGES: [(&str, &str); 11] = [("overview", "Overview"), ("runs", "Runs"), ("usage", "Usage"), ("repos", "Repositories"), ("workflows", "Workflows"), ("routing", "Routing"),
    ("providers", "Providers"), ("planes", "Control plane"), ("settings", "Settings"), ("changes", "Changelog"), ("jobs", "Jobs")];

/// What can be found from this workspace, as JSON: each a kind, a title, a line under it and its page.
pub(super) fn index(v: Option<&PlaneView>) -> String {
    let item = |kind: &str, title: &str, sub: &str, href: &str| serde_json::json!({ "k": kind, "t": title, "s": sub, "h": href });
    // (The pages are the rail's, there from the start: see `dialog`.)
    let mut all: Vec<serde_json::Value> = if v.is_none() { PAGES.iter().map(|(p, name)| item("Page", name, "", &format!("/?p={p}"))).collect() } else { vec![] };
    if let Some(v) = v {
        let (queues, default) = view_queues(v);
        all.extend(queues.iter().map(|q| item("Queue", &q.name, if q.name == default { "default" } else { "" }, &format!("/?p=queue&name={}", q.name))));
        all.extend(v.clouds().iter().map(|c| item("Provider", provider_name(v.records().provider_of(c)), c, &format!("/?p=provider&id={c}"))));
        all.extend(v.order().iter().filter_map(|p| superci_core::vendors::vendor(&p.cloud)).map(|x| item("Provider", x.name, "", &format!("/?p=provider&id={}", x.word))));
        let jobs = v.jobs();
        for r in runs_of(&jobs).iter().take(30) {
            let (name, sub) = run_names(r);
            all.push(item("Run", &name, &format!("{sub} · {}", r["branch"].as_str().unwrap_or_default()), &run_page_link(r)));
        }
        for j in jobs.iter().take(60) {
            let (name, sub) = job_names(j);
            if let Some(id) = j["job_id"].as_u64() { all.push(item("Job", &name, &sub, &format!("/?p=job&id={id}"))) }
        }
    }
    // (In the page as data, never as markup: `<` written so it cannot end the element.)
    format!(r#"<script type="application/json" data-search>{}</script>"#, serde_json::Value::Array(all).to_string().replace('<', "\\u003c"))
}

/// The rail's search line, and the dialog it opens.
pub(super) fn dialog() -> String {
    format!(r#"<button type="button" class="side-search" onclick="superciSearch()">{}<span>Search</span><kbd>⌘K</kbd></button><dialog class="dlg search-dlg" id="search" onclick="if(event.target===this)this.close()"><div class="search-box">{}<input type="search" placeholder="Search pages, queues, runs and jobs" aria-label="Search" autocomplete="off" oninput="superciFind()" onkeydown="superciFindKey(event)"><kbd>esc</kbd></div><div class="search-list" role="listbox"></div>{}</dialog>"#,
        icon("MagnifyingGlass", false), icon("MagnifyingGlass", false), index(None))
}

/// The dialog's behaviour: ⌘K (or Ctrl-K, or /) opens it; every word typed must be in a row; arrows move; Enter opens.
pub(super) const SEARCH_JS: &str = r#"<script>
function superciSearch(){var d=document.getElementById('search');if(!d)return;d.showModal();var i=d.querySelector('input');i.value='';i.focus();superciFind()}
function superciFind(){var d=document.getElementById('search'),i=d.querySelector('input'),list=d.querySelector('.search-list'),all=[];document.querySelectorAll('[data-search]').forEach(function(el){try{all=all.concat(JSON.parse(el.textContent))}catch(e){}});
var words=i.value.toLowerCase().split(/\s+/).filter(Boolean),hits=all.filter(function(x){var t=(x.k+' '+x.t+' '+x.s).toLowerCase();return words.every(function(w){return t.indexOf(w)>=0})});
if(!words.length)hits=hits.filter(function(x){return x.k!=='Job'}).slice(0,14);hits=hits.slice(0,40);list.textContent='';var last='';
hits.forEach(function(x,n){if(x.k!==last){var h=document.createElement('div');h.className='search-kind';h.textContent=x.k==='Page'?'Pages':x.k+'s';list.appendChild(h);last=x.k}var a=document.createElement('a');a.href=x.h;a.className='search-row'+(n===0?' on':'');a.setAttribute('role','option');var t=document.createElement('strong');t.textContent=x.t;a.appendChild(t);if(x.s){var s=document.createElement('small');s.textContent=x.s;a.appendChild(s)}list.appendChild(a)});
if(!hits.length){var e=document.createElement('div');e.className='search-none';e.textContent='Nothing found';list.appendChild(e)}}
function superciFindKey(e){var rows=[].slice.call(document.querySelectorAll('#search .search-row')),i=rows.findIndex(function(r){return r.classList.contains('on')});
if(e.key==='ArrowDown'||e.key==='ArrowUp'){e.preventDefault();if(!rows.length)return;if(i>=0)rows[i].classList.remove('on');i=(i+(e.key==='ArrowDown'?1:rows.length-1))%rows.length;rows[i].classList.add('on');rows[i].scrollIntoView({block:'nearest'})}
else if(e.key==='Enter'&&i>=0){e.preventDefault();location.href=rows[i].href}}
// Routing's preview: the estimates the control plane makes for a recent job of the queue, by runner (each row's
// est. finish and cost; one too small for it says so).
var superciPrev={};
function superciPreview(){var el=document.querySelector('[data-preview]');if(!el)return;var url=el.getAttribute('data-preview'),cpu=+el.getAttribute('data-preview-cpu');function fill(es){function tw(ms){var s=Math.round(ms/1000);return s<60?s+'s':Math.floor(s/60)+'m '+('0'+s%60).slice(-2)+'s'}function usd(x){return x==null?'—':x===0?'$0.00':'$'+(x<0.01?x.toFixed(4):x.toFixed(x<1?3:2))}var best={f:1/0,c:1/0};var rows=[].map.call(document.querySelectorAll('.route-list li[data-cloud]'),function(li){var c=li.getAttribute('data-cloud'),m=es.filter(function(e){return e.row===c}),e=m.filter(function(e){return +e.cpu===cpu})[0]||m[0];if(e&&e.fits!==false){if(e.finish_ms!=null)best.f=Math.min(best.f,e.finish_ms);if(e.usd!=null)best.c=Math.min(best.c,e.usd)}return[li,e]});rows.forEach(function(r){var li=r[0],e=r[1],f=li.querySelector('[data-est-finish]'),k=li.querySelector('[data-est-cost]');if(!f)return;if(!e){f.textContent='—';k.textContent='—';return}if(e.fits===false){f.innerHTML='<span class="faint">Too small</span>';k.textContent='—';return}f.textContent=e.finish_ms!=null?tw(e.finish_ms):'—';k.textContent=e.usd!=null?usd(e.usd):(e.usd_per_minute!=null?usd(e.usd_per_minute)+'/min':'—');f.classList.toggle('best',e.finish_ms!=null&&e.finish_ms===best.f);k.classList.toggle('best',e.usd!=null&&e.usd===best.c)});el.classList.add('read')}if(superciPrev[url]){fill(superciPrev[url]);return}el.classList.add('reading');var u=new URL(url,location.href),sp=new URLSearchParams(location.search);if(sp.get('w'))u.searchParams.set('w',sp.get('w'));if(sp.get('c'))u.searchParams.set('c',sp.get('c'));fetch(u.pathname+u.search,{credentials:'same-origin'}).then(function(r){return r.json()}).then(function(j){var es=j.estimates||[];superciPrev[url]=es;el.classList.remove('reading');if(document.contains(el))fill(es);if(!es.length)el.hidden=true}).catch(function(){el.hidden=true})}
// One open at a time: a run (or a job of a run) opened in place closes the one open before it.
document.addEventListener('toggle',function(e){var d=e.target;if(!d.open||!d.matches||!d.matches('details.rec,details.jrec'))return;document.querySelectorAll(d.matches('.rec')?'details.rec[open]':'details.jrec[open]').forEach(function(o){if(o!==d)o.open=false})},true);
// Linked bins: a step hovered in one figure lights that step in all of them, each saying its value then.
(function(){var on=null;function peek(g){var box=g.closest('.kpis');if(!box)return;var i=[].indexOf.call(g.parentNode.querySelectorAll(':scope>g'),g);if(on&&on!==box)unpeek();on=box;box.classList.add('peeking');box.querySelectorAll('.kpi').forEach(function(k){var gs=k.querySelectorAll('svg.spark>g'),sub=k.querySelector('.kpi-sub');gs.forEach(function(x,n){x.classList.toggle('hl',n===i)});if(!sub||!gs[i])return;if(sub.dataset.was==null)sub.dataset.was=sub.innerHTML;var t=gs[i].querySelector('title');sub.textContent=t?t.textContent:''})}
function unpeek(){if(!on)return;on.classList.remove('peeking');on.querySelectorAll('svg.spark>g.hl').forEach(function(x){x.classList.remove('hl')});on.querySelectorAll('.kpi-sub').forEach(function(s){if(s.dataset.was!=null){s.innerHTML=s.dataset.was;delete s.dataset.was}});on=null}
document.addEventListener('mouseover',function(e){var g=e.target.closest&&e.target.closest('svg.spark>g');if(g)peek(g);else if(on&&!(e.target.closest&&e.target.closest('svg.spark')))unpeek()})})();
document.addEventListener('keydown',function(e){var t=e.target,typing=t&&(t.tagName==='INPUT'||t.tagName==='TEXTAREA'||t.isContentEditable);if(((e.metaKey||e.ctrlKey)&&e.key.toLowerCase()==='k')||(e.key==='/'&&!typing)){e.preventDefault();superciSearch()}});
</script>"#;
