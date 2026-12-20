"""Exercise native plugin windows and a disposable shelf on a private desktop.
No system clipboard access, service activation, accounts or actual screen capture.
"""
import argparse
import ctypes as c
import json
import sys
import time
from pathlib import Path

from run import B, H, demo, expect, find, fn, u, w, wait
from tabs import box, children, control, parent, ping, point, send, shot, showing, type_in

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "build/pydeps"))
from PIL import Image, ImageChops

def scenario(start, job, root, profile, win, core, screens):
    main = win()
    assert u.GetDpiForWindow(main)==96
    resize = fn(u,"SetWindowPos",B,H,H,c.c_int,c.c_int,c.c_int,c.c_int,w.UINT)
    expect(resize(main,0,0,0,1420,870,0x14))
    bar = control(main,100)
    rows = sorted((slot['current'] for slot in json.loads((root / 'native-v1/apps.json').read_bytes()).values()),key=lambda app:app['order'])
    assert len(rows)==12 and len({r['order'] for r in rows})==12
    def choose(app):
        i = next(i for i, r in enumerate(rows) if r["id"]==app)
        assert send(bar,0x186,i,0)==i
        expect(u.PostMessageW(main,0x111,100|(1<<16),bar))
        def visible():
            return next((h for name,h in children(main).items() if rows[i]['title'] in name and showing(h) and parent(h)==main),None)
        wait(visible,app,50)
        h=visible()
        ping(h)
        assert box(h)==(1208,779),box(h)
        time.sleep(.9)
        return h

    def snapshot(h,name):
        ping(h)
        time.sleep(.3)
        shot(h,name)
        with Image.open(screens/(name+".png")) as im:
            assert im.size==box(h)
            assert sum(im.convert("L").histogram()[:160])>100,name
            print(name,im.size,"PASS",flush=True)
            return im.copy()
    def changed(a,b):
        assert ImageChops.difference(a,b).convert('L').point(lambda v:255 if v>20 else 0).histogram()[255]>500

    def controller(name):
        return find("Doujiao2.Native."+profile+"."+name,None)
    wait(lambda:controller("system-services") and controller("knowledge-base"),"services",40)
    for name in ("clipboard-history","lan-transfer","image-editor","drop-shelf"):
        assert not controller(name),name
    assert not (root/"clipboard-history/index.dat").exists()
    clips = choose("clipboard-history")
    first = snapshot(clips,"clipboard")
    point(clips,1012,33)
    second = snapshot(clips,"retention")
    changed(first,second)
    assert not (root/"clipboard-history/index.dat").exists()
    lan = choose("lan-transfer")
    snapshot(lan,"lan-off")
    editor = choose("image-editor")
    before = snapshot(editor,"picture")
    point(editor,108,26)
    time.sleep(1.25)
    changed(before,snapshot(editor,"canvas"))
    # Draw a red arrow on the generated canvas then verify its pixels in the
    # original-resolution PNG saved by the controller, not just the preview.
    for message,buttons,x,y in [
        (0x200,0,280,275),(0x201,1,280,275),(0x200,1,420,325),
        (0x200,1,690,460),(0x202,0,690,460)
    ]:
        expect(u.PostMessageW(editor,message,buttons,(y<<16)|x))
        time.sleep(.1)
    time.sleep(.8)
    snapshot(editor,"arrow")
    point(editor,580,26)
    gallery=root/"image-editor/gallery"
    wait(lambda:len(list(gallery.glob("*.png")))==1,"no image in gallery",15)
    with Image.open(next(gallery.glob("*.png"))) as frame:
        assert frame.size==(1920,1080)
        red=sum(n for n,(r,g,b) in frame.convert("RGB").getcolors(1<<20)
                if r>170 and g<125 and b<125)
        assert red>1000,red
    print("draw + verify saved pixels PASS",flush=True)
    shelf = choose("drop-shelf")
    before = snapshot(shelf,"shelf")
    point(shelf,1161,32)
    def floating():
        hwnd=find(None,"豆角 · 文件暂存岛")
        return hwnd if hwnd and showing(hwnd) else None
    wait(lambda:floating() and box(floating())[0]>280,"drawer did not open",15)
    drawer=floating()
    snapshot(drawer,"drawer")
    point(shelf,1161,32)
    wait(lambda:box(drawer)[0]<100,"collapsed width",12)
    snapshot(drawer,"folded")
    point(shelf,1161,32)
    wait(lambda:box(drawer)[0]>280,"expand",10)
    point(shelf,195,135)
    type_in(shelf,"staged-42")
    snapshot(shelf,"typed")
    point(shelf,1137,135)
    time.sleep(.65)
    after = snapshot(shelf,"added")
    changed(before,after)
    files=list((root/"drop-shelf").glob("*/*.txt"))
    assert len(files)==1 and files[0].read_bytes()==b"staged-42",files
    snapshot(drawer,"shared")
    wait(lambda:box(drawer)[0]<100,"timed collapse",10)
    expect(u.PostMessageW(drawer,0x10,0,0))
    wait(lambda:not floating(),"close drawer",8)
    assert choose("drop-shelf")==shelf
    print("new plugins off by default, synthetic canvas, shared drawer and auto-collapse PASS",flush=True)

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument('core',type=Path)
    parser.add_argument('--screens',type=Path,required=True)
    args=parser.parse_args()
    args.screens.mkdir(parents=True, exist_ok=True)
    sys.argv[:]=[sys.argv[0],str(args.core),"--screens",str(args.screens.resolve())]
    demo(args.core.resolve(), [], args.screens.resolve(), scenario, ())
