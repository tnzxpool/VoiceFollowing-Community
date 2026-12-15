/* Optional tiny game; only animates while opened and started. */
(()=>{
  const panel=document.querySelector('#vf-game'),canvas=document.querySelector('#vf-game-canvas');
  if(!panel||!canvas)return;
  const ctx=canvas.getContext('2d'),start=document.querySelector('#vf-game-start'),sound=document.querySelector('#vf-game-sound');
  const W=canvas.width,H=canvas.height,colors=['#f5c633','#f37748','#54b3e8','#e86380'];
  let running=false,muted=true,audio=null,frame=0,last=0,left=false,right=false,ball,paddle,bricks;
  const text=key=>typeof window.vfT==='function'?window.vfT(key):key;
  const hint=document.querySelector('#vf-game-hint');
  const translateHint=()=>{if(hint)hint.textContent=text('Muovi il mouse sul gioco per spostare la racchetta.')};
  new MutationObserver(translateHint).observe(document.documentElement,{attributes:true,attributeFilter:['lang']});
  Promise.resolve(window.vfI18nReady).then(translateHint,translateHint);
  function reset(){paddle=125;ball={x:150,y:125,vx:78,vy:-105};bricks=Array.from({length:28},(_,i)=>({x:8+(i%7)*41,y:12+Math.floor(i/7)*15,on:true,color:colors[Math.floor(i/7)]}))}
  function beep(){if(muted||!audio)return;const o=audio.createOscillator(),g=audio.createGain();o.type='sine';o.frequency.value=440;g.gain.setValueAtTime(.015,audio.currentTime);g.gain.exponentialRampToValueAtTime(.0001,audio.currentTime+.07);o.connect(g).connect(audio.destination);o.start();o.stop(audio.currentTime+.07)}
  function draw(){ctx.clearRect(0,0,W,H);for(const b of bricks)if(b.on){ctx.fillStyle=b.color;ctx.fillRect(b.x,b.y,36,9)}ctx.fillStyle='#f9d44e';ctx.fillRect(paddle,H-12,50,5);ctx.beginPath();ctx.fillStyle='#fff';ctx.arc(ball.x,ball.y,4,0,Math.PI*2);ctx.fill()}
  function stop(){running=false;cancelAnimationFrame(frame);frame=0;last=0;start.textContent=text('Avvia')}
  function step(now){if(!running||!panel.open||panel.hidden||document.hidden){stop();return}const dt=last?Math.min((now-last)/1000,.04):0;last=now;paddle=Math.max(0,Math.min(W-50,paddle+((right?1:0)-(left?1:0))*190*dt));ball.x+=ball.vx*dt;ball.y+=ball.vy*dt;
    if(ball.x<4||ball.x>W-4){ball.vx*=-1;ball.x=Math.max(4,Math.min(W-4,ball.x));beep()}if(ball.y<4){ball.vy=Math.abs(ball.vy);beep()}
    if(ball.vy>0&&ball.y>=H-17&&ball.y<=H-8&&ball.x>=paddle&&ball.x<=paddle+50){ball.vy=-Math.abs(ball.vy);ball.y=H-18;beep()}
    for(const b of bricks)if(b.on&&ball.x>=b.x&&ball.x<=b.x+36&&ball.y>=b.y&&ball.y<=b.y+9){b.on=false;ball.vy*=-1;beep();break}
    if(ball.y>H||!bricks.some(b=>b.on)){stop();reset();draw();return}draw();frame=requestAnimationFrame(step)}
  start.addEventListener('click',()=>{if(running){stop();return}running=true;start.textContent=text('Pausa');frame=requestAnimationFrame(step)});
  sound.addEventListener('click',async()=>{muted=!muted;if(!muted){audio ||= new AudioContext();await audio.resume()}sound.textContent=muted?'🔇':'🔊';sound.setAttribute('aria-pressed',String(!muted))});
  for(const [id,key] of [['#vf-game-left','left'],['#vf-game-right','right']]){const button=document.querySelector(id);const set=v=>{if(key==='left')left=v;else right=v};button.addEventListener('pointerdown',e=>{button.setPointerCapture(e.pointerId);set(true)});for(const event of ['pointerup','pointercancel','lostpointercapture'])button.addEventListener(event,()=>set(false))}
  canvas.addEventListener('pointermove',e=>{const r=canvas.getBoundingClientRect();paddle=Math.max(0,Math.min(W-50,(e.clientX-r.left)*W/r.width-25));if(!running)draw()});
  document.addEventListener('keydown',e=>{if(!panel.open||panel.hidden||!running)return;if(e.key==='ArrowLeft'){left=true;e.preventDefault()}if(e.key==='ArrowRight'){right=true;e.preventDefault()}});
  document.addEventListener('keyup',e=>{if(e.key==='ArrowLeft')left=false;if(e.key==='ArrowRight')right=false});
  panel.addEventListener('toggle',()=>{if(!panel.open)stop()});document.addEventListener('visibilitychange',()=>{if(document.hidden)stop()});reset();draw();
})();
