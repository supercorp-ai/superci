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
    // (A run's and a job's time beside it, written in the reader's own time: the same names apart.)
    let at = |mut x: serde_json::Value, ms: u64| { if ms > 0 { x["m"] = ms.into() } x };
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
            all.push(at(item("Run", &name, &format!("{sub} · {}", r["branch"].as_str().unwrap_or_default()), &run_page_link(r)), time_ms(&r["created_at"])));
        }
        for j in jobs.iter().take(60) {
            let (name, sub) = job_names(j);
            if let Some(id) = j["job_id"].as_u64() { all.push(at(item("Job", &name, &sub, &format!("/?p=job&id={id}")), j["at_ms"].as_u64().unwrap_or_default())) }
        }
    }
    // (In the page as data, never as markup: `<` written so it cannot end the element.)
    format!(r#"<script type="application/json" data-search>{}</script>"#, serde_json::Value::Array(all).to_string().replace('<', "\\u003c"))
}

/// The rail's search line, and the dialog it opens.
pub(super) fn dialog() -> String {
    format!(r#"<button type="button" class="side-search" aria-label="Search" onclick="superciSearch()">{}<span>Search</span><kbd>⌘K</kbd></button><dialog class="dlg search-dlg" id="search" onclick="if(event.target===this)this.close()"><div class="search-box">{}<input type="search" placeholder="Search pages, queues, runs and jobs" aria-label="Search" autocomplete="off" oninput="superciFind()" onkeydown="superciFindKey(event)"><kbd>esc</kbd></div><div class="search-list" role="listbox"></div>{}</dialog>"#,
        icon("MagnifyingGlass", false), icon("MagnifyingGlass", false), index(None))
}

/// The rail's search line on a page that has nothing to look through (`Board::framed`): opened on one that has.
pub(super) fn link() -> String { format!(r##"<a class="side-search" href="/#search" aria-label="Search">{}<span>Search</span></a>"##, icon("MagnifyingGlass", false)) }

/// The dialog's behaviour: ⌘K (or Ctrl-K, or /) opens it; every word typed must be in a row; arrows move; Enter opens.
pub(super) const SEARCH_JS: &str = r#"<script>
function superciSearch(){var d=document.getElementById('search');if(!d)return;d.showModal();var i=d.querySelector('input');i.value='';i.focus();superciFind()}
if(location.hash==='#search')addEventListener('load',function(){history.replaceState(null,'',location.pathname+location.search);superciSearch()});
function superciFind(){var d=document.getElementById('search'),i=d.querySelector('input'),list=d.querySelector('.search-list'),all=[];document.querySelectorAll('[data-search]').forEach(function(el){try{all=all.concat(JSON.parse(el.textContent))}catch(e){}});
var words=i.value.toLowerCase().split(/\s+/).filter(Boolean),hits=all.filter(function(x){var t=(x.k+' '+x.t+' '+x.s).toLowerCase();return words.every(function(w){return t.indexOf(w)>=0})});
if(!words.length)hits=hits.filter(function(x){return x.k!=='Job'}).slice(0,14);hits=hits.slice(0,40);list.textContent='';var last='';
hits.forEach(function(x,n){if(x.k!==last){var h=document.createElement('div');h.className='search-kind';h.textContent=x.k==='Page'?'Pages':x.k+'s';list.appendChild(h);last=x.k}var a=document.createElement('a');a.href=superciPlace.base+x.h;a.className='search-row'+(n===0?' on':'');a.setAttribute('role','option');var t=document.createElement('strong');t.textContent=x.t;a.appendChild(t);if(x.s){var s=document.createElement('small');s.textContent=x.s;a.appendChild(s)}if(x.m){var d=new Date(x.m),w=document.createElement('time');w.textContent=d.toLocaleDateString([],{day:'numeric',month:'short'})+' · '+d.toLocaleTimeString([],{hour:'2-digit',minute:'2-digit',hour12:false});a.appendChild(w)}list.appendChild(a)});
if(!hits.length){var e=document.createElement('div');e.className='search-none';e.textContent='Nothing found';list.appendChild(e)}}
function superciFindKey(e){var rows=[].slice.call(document.querySelectorAll('#search .search-row')),i=rows.findIndex(function(r){return r.classList.contains('on')});
if(e.key==='ArrowDown'||e.key==='ArrowUp'){e.preventDefault();if(!rows.length)return;if(i>=0)rows[i].classList.remove('on');i=(i+(e.key==='ArrowDown'?1:rows.length-1))%rows.length;rows[i].classList.add('on');rows[i].scrollIntoView({block:'nearest'})}
else if(e.key==='Enter'&&i>=0){e.preventDefault();location.href=rows[i].href}}
// Routing's preview: the estimates the control plane makes for a recent job of the queue, by runner (each row's
// est. finish and cost, the whole of it said when pointed at; one too small for it says so). In Auto, each price as Auto
// counts it (`counts_usd`).
var superciPrev={};
function superciPreview(){var st=document.querySelector('[data-preview]');if(!st)return;var url=st.getAttribute('data-preview'),cpu=+st.getAttribute('data-preview-cpu'),auto=st.getAttribute('data-mode')==='auto',minute=+st.getAttribute('data-minute')||0;function tw(ms){var s=Math.round(ms/1000);return s<60?s+'s':Math.floor(s/60)+'m '+('0'+s%60).slice(-2)+'s'}function usd(x){return x==null?'—':x===0?'$0.00':'$'+(x<0.01?x.toFixed(4):x.toFixed(x<1?3:2))}function cost(e){return e.usd!=null?e.usd:(e.usd_per_minute!=null&&e.run_ms!=null?e.usd_per_minute*e.run_ms/60000:null)}
function fill(es){var list=document.querySelector('.route-list');if(!list)return;var rows=[].map.call(list.querySelectorAll('li[data-cloud]'),function(li){var c=li.getAttribute('data-cloud'),m=es.filter(function(e){return e.row===c}),e=m.filter(function(e){return +e.cpu===cpu})[0]||m[0],rd=li.getAttribute('data-ready');return{li:li,e:e,rd:rd,ok:!!e&&!e.skips&&e.fits!==false&&rd!=='false'}});
var scale=Math.max.apply(null,rows.map(function(r){return r.e&&r.e.finish_ms||0}).concat([1])),best={f:1/0,c:1/0};rows.forEach(function(r){if(!r.ok)return;if(r.e.finish_ms!=null)best.f=Math.min(best.f,r.e.finish_ms);var c=cost(r.e);if(c!=null)best.c=Math.min(best.c,c)});
var win=null;if(auto){var low=1/0;rows.forEach(function(r){if(!r.ok)return;var c=r.e.counts_usd!=null?r.e.counts_usd:cost(r.e),f=r.e.finish_ms;if(c==null&&f==null)return;var sc=(c||0)+minute*(f||0)/60000+(c==null?1e6:0);if(sc<low){low=sc;win=r}})}else{win=rows.filter(function(r){return r.ok})[0]||rows.filter(function(r){return r.rd==='true'&&(!r.e||!r.e.skips&&r.e.fits!==false)})[0]||null}
var past=false;rows.forEach(function(r){var li=r.li,e=r.e,f=li.querySelector('[data-est-finish]'),k=li.querySelector('[data-est-cost]'),pk=li.querySelector('[data-pick]'),bar=li.querySelector('[data-est-bar]');li.classList.toggle('selected',r===win);k.title=e?e.text:'';if(!e||e.skips){f.textContent='—';k.textContent='—'}else if(e.fits===false){f.innerHTML='<span class="faint">Too small</span>';k.textContent='—'}else{f.textContent=e.finish_ms!=null?tw(e.finish_ms):'—';var c=cost(e);k.textContent=c!=null?usd(c):(e.usd_per_minute!=null?usd(e.usd_per_minute)+'/min':'—')}
if(bar){if(e&&e.finish_ms){bar.style.width=(100*e.finish_ms/scale)+'%';bar.firstChild.style.width=(100*(e.start_ms||0)/e.finish_ms)+'%';bar.hidden=false}else bar.hidden=true}
if(pk){if(r===win){pk.innerHTML='<b class="sel-badge">'+(auto?'':'<svg viewBox="0 0 256 256"><path d="M232.49,80.49l-128,128a12,12,0,0,1-17,0l-56-56a12,12,0,1,1,17-17L96,183,215.51,63.51a12,12,0,0,1,17,17Z"/></svg>')+'Selected</b>';past=true}else if(r.rd==='arch'&&(!e||e.skips))pk.title=e?e.text:'';else if(r.rd==='false'||e&&e.skips)pk.textContent='Skipped';else if(e&&e.fits===false)pk.textContent='Too small';else pk.textContent=(!auto&&past)?'Not tried':(e?'Considered':'No estimate')}});
var node=document.querySelector('[data-flow-pick]');if(node&&win){var nm=win.li.querySelector('.step-main strong').textContent,e=win.e,c=e?cost(e):null;var parts=['Selected'];if(e&&e.finish_ms!=null)parts.push(tw(e.finish_ms));if(c!=null)parts.push(usd(c));node.querySelector('b').textContent=nm;node.querySelector('small').textContent=parts.join(' · ');var tpl=win.li.querySelector('template[data-big]'),big=node.querySelector(':scope>.logo,:scope>.flow-core');if(tpl&&big&&tpl.content.firstElementChild)big.replaceWith(tpl.content.firstElementChild.cloneNode(true));var cid=win.li.getAttribute('data-cloud');if(node.tagName==='A')node.setAttribute('href',node.getAttribute('href').replace(/id=[^&]*/,'id='+encodeURIComponent(cid.split(':')[0])))}
st.classList.add('read')}
if(superciPrev[url]){fill(superciPrev[url]);return}var u=new URL(url,location.href),sp=new URLSearchParams(location.search);if(sp.get('w'))u.searchParams.set('w',sp.get('w'));if(sp.get('c'))u.searchParams.set('c',sp.get('c'));fetch(u.pathname+u.search,{credentials:'same-origin'}).then(function(r){return r.json()}).then(function(j){var es=j.estimates||[];superciPrev[url]=es;if(document.contains(st))fill(es)}).catch(function(){fill([])})}
// Recent runs' own tools: find among the rows, by state, and which columns show (kept on this computer).
function superciRunsApply(){var q=(window.superciRunsQ||'').toLowerCase(),st=window.superciRunsSt||'',n=0;document.querySelectorAll('.rt details.rec').forEach(function(d){var on=(!q||d.dataset.find.indexOf(q)>=0)&&(!st||d.dataset.st===st);d.hidden=!on;if(on)n++});var none=document.querySelector('.rt .rt-none');if(none)none.hidden=n>0;var off=[];try{off=JSON.parse(localStorage.getItem('superci-cols')||'[]')}catch(e){}document.querySelectorAll('.rt').forEach(function(t){['repo','branch','prov','cost','queued'].forEach(function(k){t.classList.toggle('no-'+k,off.indexOf(k)>=0)})});document.querySelectorAll('input[data-col]').forEach(function(i){i.checked=off.indexOf(i.dataset.col)<0})}
function superciListFind(v){var q=v.trim().toLowerCase();document.querySelectorAll('.list-page .jl-row[data-find],.list-page details.rec').forEach(function(r){r.hidden=!!q&&r.dataset.find.indexOf(q)<0})}
// A long list (`few`): its first rows, twenty more each time they are asked for; a search looks through all of them. What
// was typed and how many were asked for stay while the page reads itself anew, and are gone on another page.
var superciFews={};
function superciFewOf(l){var w=superciFews[l.id];if(!w||w.at!==location.search)w=superciFews[l.id]={at:location.search,q:'',more:0};return w}
function superciFew(){document.querySelectorAll('.few').forEach(function(l){var q=superciFewOf(l).q,i=l.querySelector('input[type=search]');if(i.value!==q)i.value=q;superciFewDraw(l)})}
function superciFewDraw(l){var w=superciFewOf(l),q=w.q.trim().toLowerCase(),most=(q?20:+l.dataset.few)+20*w.more,n=0,b=l.querySelector('.few-do button');l.querySelectorAll('[data-find]').forEach(function(r){var on=r.dataset.find.indexOf(q)>=0&&!!(q||r.dataset.found===undefined);r.hidden=!on||n>=most;if(on)n++});b.hidden=n<=most;b.textContent='Show '+Math.min(20,n-most)+' more';l.querySelector('.few-do span').textContent=!n?'Nothing found':n>most?most+' of '+n+(q?' found':''):q?n+' found':'All '+n}
function superciFewFind(i){var l=i.closest('.few'),w=superciFewOf(l);w.q=i.value;w.more=0;superciFewDraw(l)}
function superciFewMore(b){var l=b.closest('.few');superciFewOf(l).more++;superciFewDraw(l)}
function superciWfApply(){var f=window.superciWf||{},q=(f.q||'').toLowerCase(),n=0;document.querySelectorAll('.wf-table a.wf-row').forEach(function(r){var on=(!q||r.dataset.find.indexOf(q)>=0)&&(!f.repo||r.dataset.repo===f.repo)&&(!f.queues||(' '+r.dataset.queues+' ').indexOf(' '+f.queues+' ')>=0);r.hidden=!on;if(on)n++});var none=document.querySelector('.wf-table .rt-none');if(none)none.hidden=n>0}
function superciWfFind(v){(window.superciWf=window.superciWf||{}).q=v;superciWfApply()}
function superciWfPick(b){var f=window.superciWf=window.superciWf||{};f[b.dataset.k]=b.dataset.v;var d=b.closest('details');d.open=false;d.querySelector('summary span').textContent=b.textContent;d.querySelector('summary').classList.toggle('on',!!b.dataset.v);superciWfApply()}
function superciRunsFind(v){window.superciRunsQ=v;superciRunsApply()}
function superciRunsFilter(b){window.superciRunsSt=b.dataset.st;b.closest('details').open=false;var s=b.closest('details').querySelector('summary');s.classList.toggle('on',!!b.dataset.st);superciRunsApply()}
function superciRunsCols(i){var off=[];try{off=JSON.parse(localStorage.getItem('superci-cols')||'[]')}catch(e){}off=off.filter(function(k){return k!==i.dataset.col});if(!i.checked)off.push(i.dataset.col);try{localStorage.setItem('superci-cols',JSON.stringify(off))}catch(e){}superciRunsApply()}
// The route's field of tiles: a curved weave, its bright row joining the three nodes (blue on light, white on dark).
function superciWeave(){superciField();document.querySelectorAll('canvas[data-weave]').forEach(function(canvas){var w=canvas.clientWidth,h=canvas.clientHeight;if(!w||!h)return;var light=!matchMedia('(prefers-color-scheme: dark)').matches,scale=Math.min(2,devicePixelRatio||1);canvas.width=Math.round(w*scale);canvas.height=Math.round(h*scale);var ctx=canvas.getContext('2d');ctx.scale(scale,scale);var size=Math.max(7,Math.min(w/82,13)),mid=h*0.5;function tile(x,y,wd,ht,r,fill){ctx.fillStyle=fill;ctx.beginPath();if(ctx.roundRect)ctx.roundRect(x-wd/2,y-ht/2,wd,ht,r);else ctx.rect(x-wd/2,y-ht/2,wd,ht);ctx.fill()}
for(var j=-10;j<=10;j++){for(var i=-1;i<w/size+2;i++){var x=i*size+j*1.35,t=x/w,u=(t-0.5)*Math.PI*3,track=mid+9*Math.sin(2*u),wave=0.89+0.24*Math.sin(u*2+j*0.24)+0.1*Math.cos(u*3+j*0.11),y=track+j*size*0.61*wave,strength=Math.pow(Math.max(0,1-Math.abs(j)*0.103),1.7),fade=Math.min(1,Math.max(0,Math.sin(Math.PI*t)*2.1)),bright=strength*fade*(0.77+0.22*Math.sin(3*u+j*0.27));ctx.globalAlpha=fade*(0.53+0.47*strength);var height=size*0.97;
if(light){var edge=Math.min(1,Math.abs(j)/8),relief=(1-edge)*(0.73+0.21*Math.cos(u*3+j*0.48)),g=ctx.createLinearGradient(x,y-height/2,x,y+height/2),shade=Math.round(249-31*relief);g.addColorStop(0,'#fff');g.addColorStop(0.24,'#fafafa');g.addColorStop(1,'rgb('+shade+','+shade+','+(shade+4)+')');tile(x,y+1,size-0.72,height,size*0.26,'rgba(25,25,32,'+(0.04+0.16*relief)+')');tile(x,y,size-0.7,height-1,size*0.25,g);continue}
tile(x,y+1,size-0.65,height,size*0.26,'#02091e');var gd=ctx.createLinearGradient(x,y-height/2,x,y+height/2),col=function(v){return'rgb('+Math.round(6+bright*14*v)+','+Math.round(13+bright*86*v)+','+Math.round(29+bright*222*v)+')'};gd.addColorStop(0,col(1.35));gd.addColorStop(0.22,col(1.02));gd.addColorStop(1,col(0.41));tile(x,y,size-0.7,height-1,size*0.25,gd)}}
for(var k=0;k<w/size+2;k++){var xx=k*size,tt=xx/w;if(tt<1/6||tt>5/6)continue;ctx.globalAlpha=1;ctx.shadowColor='#1558ff';ctx.shadowBlur=light?0:15;var yy=mid+9*Math.sin((tt-0.5)*Math.PI*6),route=ctx.createLinearGradient(xx,yy-4,xx,yy+4);route.addColorStop(0,'#2376ff');route.addColorStop(1,'#0748e9');tile(xx,yy,size-0.9,size*0.56,2,light?route:'#fff')}ctx.shadowBlur=0})}
// Set up's field, as on superci.dev: a wide weave from blue to pink under the way a job takes. Each half of the way is lit once
// it is joined up; with all of it there and no job yet, a pulse goes along it.
function superciField(){document.querySelectorAll('canvas[data-field]').forEach(function(canvas){var w=canvas.clientWidth,h=canvas.clientHeight;if(!w||!h)return;var light=!matchMedia('(prefers-color-scheme: dark)').matches,scale=Math.min(2,devicePixelRatio||1),W=Math.round(w*scale),H=Math.round(h*scale);
var size=Math.max(8,Math.min(w/68,15)),mid=h/2,lit=canvas.dataset.field,run={},stops=[[20,99,251],[122,72,240],[238,96,150]];canvas.superciRun=run;canvas.width=W;canvas.height=H;var base=document.createElement('canvas');base.width=W;base.height=H;
function way(t){return mid+h*0.05*Math.sin((t-0.5)*Math.PI*6)}
function hue(t){var a=t<0.55?0:1,f=a?(t-0.55)/0.45:t/0.55;f=Math.max(0,Math.min(1,f));f=f*f*(3-2*f);return stops[a].map(function(c,n){return c+(stops[a+1][n]-c)*f})}
function rgb(c,v,add){return'rgb('+c.map(function(x){return Math.round(Math.min(255,x*v+(add||0)))}).join(',')+')'}
function tile(g,x,y,wd,ht,r,fill){g.fillStyle=fill;g.beginPath();if(g.roundRect)g.roundRect(x-wd/2,y-ht/2,wd,ht,r);else g.rect(x-wd/2,y-ht/2,wd,ht);g.fill()}
var g=base.getContext('2d');g.scale(scale,scale);for(var j=-13;j<=13;j++)for(var i=-2;i<w/size+3;i++){var x=i*size+j*1.5,t=x/w,u=(t-0.5)*Math.PI*3,lift=0.92+0.26*Math.sin(u*1.4+j*0.2)+0.1*Math.cos(u*3+j*0.12),y=way(t)+j*size*0.64*lift,near=Math.pow(Math.max(0,1-Math.abs(j)*0.066),1.3),c=hue(t+j*0.012),v=near*(0.72+0.26*Math.sin(2.4*u+j*0.31)+0.1*Math.sin(i*1.7+j*2.3)),ht=size*0.98,d=g.createLinearGradient(x,y-ht/2,x,y+ht/2);
if(light){var k=1-0.42*Math.max(0,v);d.addColorStop(0,rgb(c,1-k,255*k+8));d.addColorStop(1,rgb(c,1-k,255*k-10));tile(g,x,y+1,size-0.7,ht,size*0.26,'rgba(25,25,60,.07)')}else{d.addColorStop(0,rgb(c,v*1.05,8));d.addColorStop(0.24,rgb(c,v*0.8,7));d.addColorStop(1,rgb(c,v*0.36,5));tile(g,x,y+1,size-0.6,ht,size*0.26,'#03040c')}tile(g,x,y,size-0.8,ht-1,size*0.25,d)}
var ctx=canvas.getContext('2d'),still=canvas.dataset.wait==null||matchMedia('(prefers-reduced-motion: reduce)').matches;ctx.scale(scale,scale);
function draw(now){ctx.clearRect(0,0,w,h);ctx.drawImage(base,0,0,w,h);var head=1/6+((now%3000)/3000)*0.86;for(var k=0;k<w/size+2;k++){var x=k*size,t=x/w;if(t<1/6||t>5/6)continue;var on=lit[t<0.5?0:1]==='1',y=way(t),a=1;if(on&&!still){var b=head-t;a=0.3+0.7*(b<0?Math.exp(-b*b/0.0002):Math.exp(-b*b/0.012))}ctx.globalAlpha=on?a:1;ctx.shadowColor=light?'#1558ff66':'#7ea6ff';ctx.shadowBlur=on&&(still||a>0.5)?10:0;tile(ctx,x,y,size-1,size*0.62,2.5,on?(light?'#1453f5':'#fff'):(light?'#c9ccd8':'#141823'))}ctx.globalAlpha=1;ctx.shadowBlur=0}
draw(1500);if(still)return;var last=0;(function step(now){if(!canvas.isConnected||canvas.superciRun!==run)return;if(now-last>40){last=now;draw(now)}requestAnimationFrame(step)})(performance.now())})}
addEventListener('resize',function(){superciWeave()});matchMedia('(prefers-color-scheme: dark)').addEventListener('change',function(){superciWeave()});
// One open at a time: a run (or a job of a run) opened in place closes the one open before it.
document.addEventListener('toggle',function(e){var d=e.target;if(!d.open||!d.matches||!d.matches('details.rec,details.jrec'))return;document.querySelectorAll(d.matches('.rec')?'details.rec[open]':'details.jrec[open]').forEach(function(o){if(o!==d)o.open=false})},true);
// Linked bins: a step hovered in one figure lights that step in all of them, each saying its value then.
(function(){var on=null;function peek(g){var box=g.closest('.kpis');if(!box)return;var i=[].indexOf.call(g.parentNode.querySelectorAll(':scope>g'),g);if(on&&on!==box)unpeek();on=box;box.classList.add('peeking');box.querySelectorAll('.kpi').forEach(function(k){var gs=k.querySelectorAll('svg.spark>g'),sub=k.querySelector('.kpi-sub');gs.forEach(function(x,n){x.classList.toggle('hl',n===i)});if(!sub||!gs[i])return;if(sub.dataset.was==null)sub.dataset.was=sub.innerHTML;var t=gs[i].querySelector('title');sub.textContent=t?t.textContent:''})}
function unpeek(){if(!on)return;on.classList.remove('peeking');on.querySelectorAll('svg.spark>g.hl').forEach(function(x){x.classList.remove('hl')});on.querySelectorAll('.kpi-sub').forEach(function(s){if(s.dataset.was!=null){s.innerHTML=s.dataset.was;delete s.dataset.was}});on=null}
document.addEventListener('mouseover',function(e){var g=e.target.closest&&e.target.closest('svg.spark>g');if(g)peek(g);else if(on&&!(e.target.closest&&e.target.closest('svg.spark')))unpeek()})})();
document.addEventListener('keydown',function(e){var t=e.target,typing=t&&(t.tagName==='INPUT'||t.tagName==='TEXTAREA'||t.isContentEditable);if(((e.metaKey||e.ctrlKey)&&e.key.toLowerCase()==='k')||(e.key==='/'&&!typing)){e.preventDefault();superciSearch()}});
</script>"#;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A job's time beside it where it has one; one kept with none (0): no time.
    #[test]
    fn a_found_job_carries_its_time_only_when_it_has_one() {
        let plane = Plane::Cloudflare { account_id: "a1".into(), account_name: "Acme Inc.".into(), script: "superci".into(), url: "https://superci.acme.workers.dev".into(), plane_id: "p1".into(), label: "superci".into() };
        let job = |id: u64, at: u64| json!({ "job_id": id, "run_id": 0, "repo": "acme/app", "name": "test", "state": "done", "conclusion": "success", "cloud": "cloudflare", "at_ms": at });
        let view = PlaneView { plane, online: true, github: true, installed: true, aws: false, runners: true, gitlab: false, gitea: false, moved_to: None, standby: false, version: None,
            status: Some(json!({ "jobs": [job(1, 1_790_000_000_000), job(2, 0)] })) };
        let html = index(Some(&view));
        let found: serde_json::Value = serde_json::from_str(html.trim_start_matches(r#"<script type="application/json" data-search>"#).trim_end_matches("</script>")).unwrap();
        let at = |id: u64| found.as_array().unwrap().iter().find(|x| x["k"] == "Job" && x["h"] == format!("/?p=job&id={id}")).map(|x| x.get("m").cloned());
        assert_eq!((at(1), at(2)), (Some(Some(1_790_000_000_000u64.into())), Some(None)), "{found}");
    }

    /// Each queue is found by its name, the default one said so; with no control plane, the pages alone. The rail's
    /// search opens a dialog holding those pages.
    #[test]
    fn queues_are_found_the_default_said_and_the_pages_without_a_control_plane() {
        let plane = Plane::Cloudflare { account_id: "a1".into(), account_name: "Acme Inc.".into(), script: "superci".into(), url: "https://superci.acme.workers.dev".into(), plane_id: "p1".into(), label: "superci".into() };
        let view = PlaneView { plane, online: true, github: true, installed: true, aws: false, runners: true, gitlab: false, gitea: false, moved_to: None, standby: false, version: None,
            status: Some(json!({ "jobs": [], "routing": { "default_queue": "standard", "order": [] }, "queues": [{ "name": "standard", "order": [] }, { "name": "release", "order": [] }] })) };
        let found = |html: String| -> Vec<serde_json::Value> { serde_json::from_str::<serde_json::Value>(html.trim_start_matches(r#"<script type="application/json" data-search>"#).trim_end_matches("</script>")).unwrap().as_array().unwrap().clone() };
        let queues: Vec<(String, String)> = found(index(Some(&view))).iter().filter(|x| x["k"] == "Queue").map(|x| (x["t"].as_str().unwrap_or_default().to_string(), x["s"].as_str().unwrap_or_default().to_string())).collect();
        assert_eq!(queues, [("standard".to_string(), "default".to_string()), ("release".to_string(), String::new())]);
        let pages = found(index(None));
        assert!(pages.len() == PAGES.len() && pages.iter().all(|x| x["k"] == "Page"));
        let d = dialog();
        assert!(d.starts_with(r#"<button type="button" class="side-search" aria-label="Search" onclick="superciSearch()">"#) && d.contains(r#"<dialog class="dlg search-dlg" id="search""#) && d.contains(&index(None)), "{d}");
    }
}
