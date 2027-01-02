{
const secs=[...document.querySelectorAll('section')],links=[...document.querySelectorAll('nav ol ol a')],at=document.getElementById('at'),pc=document.getElementById('pc'),name=at.textContent;
let wait=0;
const draw=()=>{wait=0;const max=document.documentElement.scrollHeight-innerHeight,end=scrollY>=max-2;
  let n=-1;secs.forEach((s,i)=>{if(s.getBoundingClientRect().top<innerHeight*.3)n=i});if(end&&max>0)n=secs.length-1;
  links.forEach((a,i)=>i===n?a.setAttribute('aria-current','true'):a.removeAttribute('aria-current'));
  at.textContent=n<0?name:secs[n].querySelector('h2').textContent;
  pc.textContent=end?'(END)':Math.round(100*scrollY/max)+'%'};
const ask=()=>{wait||=requestAnimationFrame(draw)};
addEventListener('scroll',ask,{passive:true});addEventListener('resize',ask);draw();
// Keep the page's own place in the contents in view.
const nav=document.querySelector('nav'),here=nav.querySelector('[aria-current=page]');
if(here&&nav.scrollHeight>nav.clientHeight)nav.scrollTop=here.offsetTop-nav.clientHeight/3;
document.addEventListener('click',async e=>{const b=e.target.closest('.bar button');if(!b)return;
  const code=b.closest('.code').querySelector('code');let ok=true;
  try{await navigator.clipboard.writeText(code.textContent)}catch{ok=false;const r=document.createRange();r.selectNodeContents(code);const s=getSelection();s.removeAllRanges();s.addRange(r)}
  b.textContent=ok?'Copied':'Selected';setTimeout(()=>b.textContent='Copy',1500)});
// The theme: the guide's own until the reader chooses one, and then that one in every guide
// that keeps its choice in the same place. The head has put it on before the page is drawn.
const themes=document.querySelector('.themes'),squares=[...themes.children],root=document.documentElement,own=squares.find(s=>s.checked).value;
const wear=t=>{const known=squares.find(s=>s.value===t);(known||squares.find(s=>s.value===own)).checked=true;
  if(known)root.dataset.theme=t;else delete root.dataset.theme};
themes.hidden=false;wear(root.dataset.theme);
themes.addEventListener('change',e=>{wear(e.target.value);try{localStorage.setItem('guide-theme',e.target.value)}catch{}});
addEventListener('storage',e=>{if(e.key==='guide-theme')wear(e.newValue)});
// Search: a section with every word, a word in a heading counting for more. When none has them
// all, as with a whole message that holds the reader's own names, those with most of them.
const box=nav.querySelector('input'),found=nav.querySelector('.found'),tree=nav.querySelector('.tree');
const say=t=>{const p=document.createElement('p');p.textContent=t;found.append(p)};
box.addEventListener('input',()=>{const words=[...new Set(box.value.toLowerCase().split(/\s+/).filter(Boolean))];
  tree.hidden=words.length>0;found.hidden=!words.length;found.replaceChildren();if(!words.length)return;
  const all=GUIDE.map(r=>{const head=(r[2]||r[1]).toLowerCase(),page=r[1].toLowerCase(),text=r[3].toLowerCase();let n=0,have=0;
    for(const w of words){const s=(head.includes(w)?8:0)+(page.includes(w)?3:0)+(text.includes(w)?1:0);if(s)have++;n+=s}return[have,n,r]})
    .sort((a,b)=>b[0]-a[0]||b[1]-a[1]);
  const whole=all.filter(h=>h[0]===words.length),near=words.length>2?all.filter(h=>h[0]*2>=words.length).slice(0,8):[];
  if(!whole.length)say(near.length?'Nothing has all of those words. Closest:':'Nothing has all of those words.');
  for(const[,,r]of whole.length?whole.slice(0,20):near){const a=document.createElement('a');a.href=r[0];a.textContent=r[2]||r[1];
    if(r[2]){const s=document.createElement('small');s.textContent=r[1];a.append(s)}found.append(a)}});
box.addEventListener('keydown',e=>{if(e.key==='Enter')found.querySelector('a')?.click();if(e.key==='Escape'){box.value='';box.dispatchEvent(new Event('input'));box.blur()}});
addEventListener('keydown',e=>{if(e.key==='/'&&!document.activeElement.matches('[type=search],textarea')){e.preventDefault();box.focus()}});
if(matchMedia('(prefers-reduced-motion:reduce)').matches)document.querySelectorAll('.art svg').forEach(s=>s.pauseAnimations());
}
