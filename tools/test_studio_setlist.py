"""Run against a disposable copy of a Studio package, with no personal library."""
import argparse, shutil, subprocess, tempfile, sys
from pathlib import Path
from playwright.sync_api import sync_playwright

def test_ui(url, channel):
    with sync_playwright() as pw:
        browser=pw.chromium.launch(channel=channel,args=['--disable-background-networking','--mute-audio'])
        page=browser.new_page(viewport={'width':1280,'height':800},has_touch=True)
        page.set_default_timeout(6000)
        errors=[]
        page.on('pageerror',lambda e: errors.append(str(e)))
        try:
            # Keep the synthetic songs across background /api/state refreshes.
            def fixture(route):
                response=route.fetch()
                state=response.json()
                songs=[dict(id='song'+str(i),title='Un titolo molto lungo da controllare sulla riga della scaletta' if i%2 else 'Brano '+str(i),
                            artist='Gruppo '+str(i),tracks=[],duration=180,available=True) for i in range(32)]
                state.update(library=songs,setlists=[dict(id='abc123abc123',title='Serata',songIds=[song['id'] for song in songs])])
                route.fulfill(response=response,json=state)
            page.route('**/api/state*',fixture)
            page.goto(url)
            page.wait_for_timeout(1200)
            for selector in ('#vf-language[open] button','#vf-first[open] #first-skip'):
                if page.locator(selector).first.is_visible():
                    if 'registration' in selector:page.keyboard.press('Escape')
                    else:page.locator(selector).first.click()
                    page.wait_for_timeout(450)
            page.locator('[data-view="scalette"]:visible').first.tap()
            page.locator('#setlist-items .setlist-item').first.wait_for(timeout=10000)
            page.wait_for_timeout(3700)
            for width in (1280,1024,768,390):
                page.set_viewport_size(dict(width=width,height=800))
                page.wait_for_timeout(180)
                metrics=page.locator('#setlist-items').evaluate("""list=>{
                    const rows=Array.from(list.querySelectorAll('.setlist-item'));
                    const rect=list.getBoundingClientRect();
                    return [rows.length,Math.max(...rows.map(r=>r.offsetHeight)),
                        rows.filter(r=>r.getBoundingClientRect().bottom<=Math.min(rect.bottom,innerHeight)).length,
                        list.scrollWidth-list.clientWidth,Math.round(rect.right)]
                }""")
                count,height,visible,overflow,right=metrics
                print(width,metrics,flush=True)
                assert count==32 and height<=48 and visible>=7 and overflow<=1 and right<=width
            page.locator('.setlist-item .item-actions button:last-child').nth(1).tap()
            dlg=page.locator('#vfSongInfo')
            assert 'molto lungo' in dlg.inner_text()
            assert dlg.locator('footer button').count()==4
            page.keyboard.press('Escape')
            assert not dlg.is_visible()
            assert not errors,errors
        finally:
            browser.close()

if __name__=='__main__':
    args=argparse.ArgumentParser()
    args.add_argument('programma',type=Path)
    args.add_argument('--channel',default='chrome')
    opts=args.parse_args()
    with tempfile.TemporaryDirectory() as work:
        root=Path(work).resolve()
        src=opts.programma.resolve()
        exe='vf-server-rs'+('.exe' if sys.platform=='win32' else '')
        for name in (exe,'VF-PORTABLE-EXPERIMENTAL','portable.json'):
            if (src/name).exists():shutil.copy(src/name,root/name)
        shutil.copytree(src/'ui',root/'ui')
        for d in ('StemBatch/.tools','data','.runtime'):(root/d).mkdir(parents=True)
        (root/'data/catalog.json').write_text('{"songs":[]}')
        (root/'data/state.json').write_text('{"setlists":[],"pendingSongs":{}}')
        proc=subprocess.Popen([root/exe,'--portable','--port','0'],cwd=root,stdout=subprocess.PIPE,text=True)
        try:
            url=proc.stdout.readline().strip().split()[-1]
            assert url.startswith("http://127.0.0.1:")
            test_ui(url,opts.channel)
        finally:
            proc.terminate()
            proc.wait(timeout=10)
