#!/usr/bin/env python3
"""Compare camera paths on identical 30 fps footage; no model/remote media."""
import argparse
import statistics
import subprocess
import tempfile
import time
from pathlib import Path
import numpy as np

W, H, OUT_W, CAM_H, FPS = 640, 360, 320, 180, 30
START, GAP_START, GAP_END, END = 30, 74, 94, 190
K0, K1, K2 = 30, 110, 189
KEPT = [n for n in range(START, END) if not GAP_START <= n < GAP_END]
LOST = set(range(101, 109))
GRID_Y, GRID_X = np.ogrid[:H,:W]
TARGET_LAYER = "crop=320:160:0:200,scale=320:180"

def interpolate(n, values, steps=False):
    a,b,c = values
    if steps:
        return c if n >= K2 else b if n >= K1 else a
    if n < K1:
        return a + (b-a)*max(0,min(1,(n-K0)/(K1-K0)))
    return b + (c-b)*max(0,min(1,(n-K1)/(K2-K1)))

def phases(variable):
    return lambda v: (
        f"{v[0]}+({v[1]-v[0]})*clip((({variable})-{K0})/{K1-K0},0,1)"
        f"+({v[2]-v[1]})*clip((({variable})-{K1})/{K2-K1},0,1)"
    )

X = (122., 290., 453.)
Y = (107., 142., 172.)
SIZES = {"pan": (224.,224.,224.), "pan+zoom": (224.,150.,200.)}

def synth(path):
    bg=(55 + GRID_X*(0.08*640/W) + GRID_Y*(0.04*360/H)).astype(np.uint8)
    chroma = bytes([128]) * (W*H//2)
    with path.open("wb") as out:
        for i in range(END):
            x,y = interpolate(i,X),interpolate(i,Y)
            frame=bg.copy()
            if i not in LOST:
                scale=W/640
                face=(GRID_X-x)**2/(9.*scale)**2+(GRID_Y-y)**2/(8.*scale)**2<=1.
                frame[face]=236
                for eye in (-3,3):
                    frame[(GRID_X-x-eye*scale)**2+(GRID_Y-y+2*scale)**2<1.6*scale**2]=30
            out.write(frame.tobytes())
            out.write(chroma)

def case_filter(name, kind):
    sizes=SIZES[kind]
    # Source frame continuity must survive a head trim and an internal cut.
    def source(n):
        return f"{START}+{n}+{GAP_END-GAP_START}*gte({n},{GAP_START-START})"
    uv=[tuple(x-s/2 for x,s in zip(X,sizes)),tuple(y-s*9/32 for y,s in zip(Y,sizes)),
        tuple(x+s/2 for x,s in zip(X,sizes)),tuple(y+s*9/32 for y,s in zip(Y,sizes))]
    if name=="perspective":
        e=phases(source("(in-1)"))
        x0,y0,x1,y1=map(e,uv)
        # Match production's union ROI perf optimization.
        ix=int(min(uv[0])//2*2); iy=int(min(uv[1])//2*2)
        ir=int(np.ceil(max(uv[2])/2)*2); ib=int(np.ceil(max(uv[3])/2)*2)
        x0,x1=f"({x0})-{ix}",f"({x1})-{ix}"
        y0,y1=f"({y0})-{iy}",f"({y1})-{iy}"
        return (
            f"crop={ir-ix}:{ib-iy}:{ix}:{iy},"
            f"perspective=x0='{x0}':x1='{x1}':x2='{x0}':x3='{x1}':"
            f"y0='{y0}':y1='{y0}':y2='{y1}':y3='{y1}':eval=frame,"
            f"scale={OUT_W}:{CAM_H}:flags=bicubic"
        )
    if name=="crop-int":
        e=phases(source("n"))
        return f"crop={sizes[0]:.0f}:{sizes[0]*9/16:.0f}:x='{e(uv[0])}':y='{e(uv[1])}':exact=1,scale={OUT_W}:{CAM_H}:flags=bicubic"
    if name=="zoompan":
        e=phases(source("on"))
        return f"zoompan=z='{W}/({e(sizes)})':x='{e(uv[0])}':y='{e(uv[1])}':d=1:s={OUT_W}x{CAM_H}:fps={FPS}"
    raise ValueError(name)

def camera_graph(name, kind):
    if name!="stepped":
        return f"[c]{case_filter(name,kind)},setsar=1[cam]"
    # Original step method: one fixed crop per split/trim/concat branch.
    parts=["[c]split=3[s0][s1][s2]"]
    for i, key in enumerate((K0,K1,K2)):
        begin=KEPT.index(key)
        end=KEPT.index((K0,K1,K2)[i+1]) if i<2 else len(KEPT)
        crop_w=int(SIZES[kind][i])//2*2
        crop_h=int(crop_w*9/16)//2*2
        x=int(X[i]-crop_w/2); y=int(Y[i]-crop_h/2)
        parts.append(f"[s{i}]trim=start_frame={begin}:end_frame={end},setpts=PTS-STARTPTS,crop={crop_w}:{crop_h}:{x}:{y}:exact=1,scale={OUT_W}:{CAM_H}:flags=bicubic,setsar=1[c{i}]")
    parts.append("[c0][c1][c2]concat=n=3:v=1:a=0,settb=1/30,setpts=N[cam]")
    return ";".join(parts)

def run(path, graph_camera):
    graph=(f"[0:v]trim=start_frame={START}:end_frame={END},"
           f"select='not(between(n,{GAP_START-START},{GAP_END-START-1}))',settb=1/30,setpts=N,split[c][g];"
           f"{graph_camera};[g]{TARGET_LAYER},setsar=1[game];"
           "[cam][game]vstack=shortest=1[out]")
    cmd=['ffmpeg','-hide_banner','-loglevel','error','-threads','1','-filter_complex_threads','1',
         '-f','rawvideo','-pix_fmt','yuv420p','-s',f'{W}x{H}','-r',str(FPS),'-i',str(path),
         '-filter_complex',graph,'-map','[out]','-fps_mode','passthrough','-threads','1','-pix_fmt','yuv420p','-f','rawvideo','-']
    t=time.perf_counter(); result=subprocess.run(cmd,capture_output=True,check=True)
    data=result.stdout; elapsed=time.perf_counter()-t
    assert len(data)==len(KEPT)*OUT_W*2*CAM_H*3//2,(len(data), len(KEPT)*OUT_W*2*CAM_H*3//2)
    return np.frombuffer(data,dtype=np.uint8).reshape(len(KEPT),-1), elapsed

def metrics(video,kind):
    luma=video[:,:OUT_W*2*CAM_H].reshape(len(KEPT),2*CAM_H,OUT_W)
    center_error=[]; zoom_error=[]; leaps=[]; prev=None; visible=0
    for i, n in enumerate(KEPT):
        if n in LOST:
            prev=None
            continue
        yy,xx=np.where(luma[i,:CAM_H]>205)
        if not len(xx):
            prev=None
            continue
        visible+=1
        center=(float(xx.mean()),float(yy.mean()))
        center_error.append(np.hypot(center[0]-(OUT_W-1)/2,center[1]-(CAM_H-1)/2))
        expected_radius=9*(W/640)*OUT_W/interpolate(n,SIZES[kind])
        zoom_error.append(abs((xx.max()-xx.min()+1)/2-expected_radius))
        if prev is not None and n==prev[0]+1:
            leaps.append(np.hypot(center[0]-prev[1][0],center[1]-prev[1][1]))
        prev=n,center
    ref=luma[0,CAM_H:].astype(np.int16)
    game_delta=max(int(abs(luma[i,CAM_H:].astype(np.int16)-ref).max()) for i in range(len(KEPT)))
    return visible, statistics.mean(center_error), max(leaps), statistics.mean(zoom_error), game_delta

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--scale",type=int,choices=(1,3),default=1)
    parser.add_argument("--scenario",choices=("pan","pan+zoom"))
    args=parser.parse_args()
    global W,H,OUT_W,CAM_H,GRID_Y,GRID_X,TARGET_LAYER,X,Y,SIZES
    k=args.scale
    W*=k; H*=k; OUT_W*=k; CAM_H*=k
    X=tuple(v*k for v in X); Y=tuple(v*k for v in Y)
    SIZES={kind:tuple(x*k for x in sizes) for kind,sizes in SIZES.items()}
    GRID_Y,GRID_X=np.ogrid[:H,:W]
    TARGET_LAYER=f"crop={320*k}:{160*k}:0:{200*k},scale={OUT_W}:{CAM_H}"
    with tempfile.TemporaryDirectory(prefix="fc-camera-eval-") as directory:
        path=Path(directory)/"same-fixture.yuv"
        synth(path)
        print("scenario,method,frames,face_visible,center_mean_px,adjacent_jump_px,zoom_radius_mae_px,game_max_luma_change,median_fps")
        for kind in ([args.scenario] if args.scenario else SIZES):
            methods=["stepped","perspective","zoompan"]
            if kind=="pan":
                methods.insert(1,"crop-int")
            for name in methods:
                f=camera_graph(name,kind)
                seconds=[]
                for _ in range(3):
                    video,t=run(path,f)
                    seconds.append(t)
                fps=len(KEPT)/statistics.median(seconds)
                v,e,j,z,g=metrics(video,kind)
                print(f"{kind},{name},{len(KEPT)},{v},{e:.3f},{j:.3f},{z:.3f},{g},{fps:.1f}")
                del video
if __name__=="__main__":
    main()
