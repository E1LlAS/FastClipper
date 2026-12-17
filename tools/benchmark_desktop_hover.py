# Compare synthetic hover inputs; requires FFmpeg and Linux wait4 metrics.
import os, subprocess as s, statistics, tempfile, time
from pathlib import Path
complete=[]
with tempfile.TemporaryDirectory() as d:
 d=Path(d)
 fixtures=[('640x360_6s','640x360',6),('360x640_6s','360x640',6),('1920x1080_8s','1920x1080',8),('1280x720_1s','1280x720',1)]
 for name,size,length in fixtures:
  f=d/f'{name}.mp4'
  s.run(['ffmpeg','-hide_banner','-loglevel','error','-y','-f','lavfi','-i',f'testsrc2=s={size}:r=30:d={length}','-c:v','libx264','-preset','ultrafast','-threads','2',str(f)],check=True)
  metrics={k:[] for k in ('old4','stream8','stream12','stream12_threads2')}
  for i in range(7):
   order=('old4','stream8','stream12','stream12_threads2') if i%2 else ('stream12_threads2','stream12','stream8','old4')
   for k in order:
    old=k=='old4'; frame_target=12 if old else 20 if k=='stream8' else 30
    start=time.monotonic()
    cmd=['ffmpeg','-hide_banner','-loglevel','error','-y']
    if k=='stream12_threads2': cmd.extend(['-filter_threads','2','-threads','2'])
    if not old: cmd.extend(['-protocol_whitelist','file','-ss',str(min(length*.1,max(0.,min(5.,length-3))))])
    cmd.extend(['-i',str(f)])
    if not old: cmd.extend(['-map','0:v:0','-an','-sn','-dn'])
    else: cmd.append('-an')
    cmd.extend(['-frames:v',str(frame_target),'-vf',f'fps={4 if old else 8 if k=='stream8' else 12},scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2','-f','rawvideo','-pix_fmt','rgb24','-'])
    p=s.Popen(cmd,stdout=s.PIPE)
    if k.startswith('stream'):
     first=p.stdout.read(43200)
     ready=time.monotonic()-start
     data=first+p.stdout.read()
    else:
     data=p.stdout.read()
    _, code, usage=os.wait4(p.pid,0)
    p.returncode=os.waitstatus_to_exitcode(code)
    code=p.returncode
    if not k.startswith('stream'): ready=time.monotonic()-start
    end=time.monotonic()-start
    assert code==0 and len(data)%43200==0,(name,k,code,len(data))
    metrics[k].append((ready,end,len(data),len(data)//43200,usage.ru_maxrss))
  for k,trials in metrics.items():
   r=tuple(round(statistics.median(t[j] for t in trials)*1000,1) if j<2 else int(statistics.median(t[j] for t in trials)) for j in range(5))
   print(name,k,*r)
