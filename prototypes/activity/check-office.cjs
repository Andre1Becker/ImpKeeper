const {chromium}=require('playwright'),assert=require('assert'),fs=require('fs'),path=require('path');
const out=process.env.OFFICE_OUT||require('os').tmpdir();
(async()=>{
  const b=await chromium.launch({executablePath:process.env.CHROMIUM||'/usr/bin/chromium'});
  try{
    const p=await b.newPage({viewport:{width:1280,height:900},reducedMotion:'reduce'});
    const errors=[],external=[];
    p.on('pageerror',e=>{errors.push(e.message);console.log('PAGEERROR',e.message)});
    p.on('console',m=>{if(m.type()==='error')console.log('CONSOLE',m.text())});
    p.on('request',r=>{if(!r.url().startsWith('file:'))external.push(r.url())});
    await p.goto('file://'+process.cwd()+'/prototypes/activity/pixel-office.html');
    assert.equal(await p.locator('#play').innerText(),'Play');
    assert.equal(await p.locator('#speed').count(),0);
    assert.equal(await p.locator('#achList').count(),0);
    const body=await p.locator('body').innerText();
    assert(!/achievement/i.test(body),'achievement text still visible');
    for(const name of ['ACH','unlocked','inspected','checkAch','renderAch','showToast','unlock']){
      const present=await p.evaluate(n=>{try{return eval('typeof '+n)!=='undefined'}catch(e){return false}},name);
      assert.equal(present,false,'symbol still defined: '+name);
    }
    for(const width of [390,1280]){
      await p.setViewportSize({width,height:900});
      assert(await p.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'overflow '+width);
    }
    await p.setViewportSize({width:1280,height:900});
    const at=([x,y])=>p.evaluate(([x,y])=>{const r=cv.getBoundingClientRect();return [r.left+x*r.width/640,r.top+y*r.height/360]},[x,y]);
    // t=21: all seven actors present. Click five distinct workers.
    await p.evaluate(()=>{time=21;paint(time)});
    const seats=[[100,150],[230,150],[100,290],[230,290],[448,200]];
    for(let i=0;i<seats.length;i++){
      const [cx,cy]=await at(seats[i]);
      await p.mouse.click(cx,cy);
      const txt=await p.locator('#inspectBody').innerText();
      assert(txt.includes(['Mina','Eli','Jo','Sam','Ada'][i]),'inspector '+i+' '+txt);
    }
    assert((await p.locator('#inspectBody').innerText()).includes('scan_logs'));
    // arrow keys cycle among present workers
    await p.locator('#scene').focus();
    await p.keyboard.press('ArrowRight');
    assert((await p.locator('#inspectBody').innerText()).includes('Bo'),'arrow cycles to Bo');
    // buttons: play/pause and replay
    await p.click('#play'); await p.waitForTimeout(300); await p.click('#play');
    assert.equal(await p.locator('#play').innerText(),'Play');
    await p.click('#replay');
    assert.equal(await p.evaluate(()=>time),0);
    // departure check: by t=45.5 Jo and Sam have gone home; only Mina and Eli remain
    const present=await p.evaluate(()=>{paint(45.5);return lastA.map(a=>a.present)});
    assert.deepEqual(present,[true,true,false,false,false,false,false]);
    // Q240: desks stay visible and ambient animations (plant region) keep running after workers left
    const probe=await p.evaluate(()=>{
      const count=(t,x0,y0,x1,y1,rgb)=>{paint(t);const d=ctx.getImageData(x0,y0,x1-x0,y1-y0).data;let n=0;for(let i=0;i<d.length;i+=4){if(d[i]===rgb[0]&&d[i+1]===rgb[1]&&d[i+2]===rgb[2])n++}return n};
      const hash=(t,x0,y0,x1,y1)=>{paint(t);return ctx.getImageData(x0,y0,x1-x0,y1-y0).data.join(',')};
      const wood=[241,173,107];
      const deskCounts={t0:count(0,42,281,160,303,wood),t455:count(45.5,42,281,160,303,wood)};
      const ambA=hash(45.5,0,100,45,136),ambB=hash(46.1,0,100,45,136);
      const tick=[62,124,90];
      const ticks={t0:count(0,196,8,292,52,tick),t455:count(45.5,196,8,292,52,tick)};
      const energyRed=[200,75,75];
      const water=[191,230,242];
      const drinks={samBefore:count(16.0,195,265,220,292,energyRed),samAfter:count(17.0,195,265,220,292,energyRed),
                    joBefore:count(8.0,108,265,134,292,water),joAfter:count(9.5,108,265,134,292,water)};
      return {deskCounts,ambChanged:ambA!==ambB,ticks,drinks};
    });
    assert(probe.deskCounts.t0>200&&probe.deskCounts.t455>200,'Jo desk must stay at t=0 and after leaving: '+JSON.stringify(probe.deskCounts));
    assert(probe.ambChanged,'plant ambient animation must keep changing after workers left');
    assert(probe.ticks.t455>probe.ticks.t0,'whiteboard must add completed-task ticks');
    assert(probe.drinks.samBefore===0&&probe.drinks.samAfter>0,'energy drink must appear later: '+JSON.stringify(probe.drinks));
    assert(probe.drinks.joBefore===0&&probe.drinks.joAfter>0,'water must appear later: '+JSON.stringify(probe.drinks));
    console.log('probe',JSON.stringify(probe));
    // screenshots at three beats
    await p.evaluate(()=>{sel=-1;paint(0)});
    await p.screenshot({path:path.join(out,'office-start.png'),fullPage:true});
    await p.evaluate(()=>{paint(21)});
    await p.screenshot({path:path.join(out,'office-mid.png'),fullPage:true});
    await p.evaluate(()=>{paint(45.5)});
    await p.screenshot({path:path.join(out,'office-end.png'),fullPage:true});
    await p.setViewportSize({width:390,height:900});
    await p.evaluate(()=>{paint(21)});
    await p.screenshot({path:path.join(out,'office-mobile.png'),fullPage:true});
    await p.setViewportSize({width:1280,height:900});
    // frame export for the GIF (10 fps over 48 s)
    const dir=path.join(out,'office-frames');fs.mkdirSync(dir,{recursive:true});
    for(let i=0;i<480;i++){
      const data=await p.evaluate(t=>{paint(t);return cv.toDataURL().split(',')[1]},i/10);
      fs.writeFileSync(path.join(dir,i+'.png'),Buffer.from(data,'base64'));
    }
    assert.equal(errors.length,0);assert.equal(external.length,0);
    console.log('offline ok, no page errors, controls/inspector/desks/ambient/whiteboard/drinks verified, 480 frames written');
  }finally{await b.close()}
})();
