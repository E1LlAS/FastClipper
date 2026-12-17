# Compare audio filters on a generated Flite speech + seeded noise fixture.
import numpy as np, pathlib, re, subprocess, json, time, sys
root=pathlib.Path(__file__).resolve().parents[1]
src=(root/'src/edit/audio_tools.rs').read_text()
enhance=re.search(r'const ENHANCE: &str\s*=\s*"([^"]+)"',src).group(1)
def render(*a,source=None):
 p=subprocess.run(["ffmpeg","-v","error","-nostdin",*a,"-ac","1","-ar","48000","-f","f32le","-"],input=source,stdout=subprocess.PIPE,check=True)
 return np.frombuffer(p.stdout,dtype=np.float32)
def words(text):
 return render("-f","lavfi","-i","flite=voice=slt:text="+text)
rate=48000
one=words("This is a quiet voice with a steady noise in the microphone")
two=words("Now the speaker gets louder and finishes the sentence")
def normalized(s,level):return s * (10**(level/20)/max(np.abs(s)))
a=normalized(one,-22)
b=normalized(two,-6)
pause=np.zeros(int(1.0*rate),np.float32)
source=np.concatenate([a,pause,b])
noise=np.random.default_rng(42).normal(0,0.008,source.size).astype(np.float32)
noisy=source+noise
def stats(v):
 n=min(len(v),len(source))
 rms=lambda w: round(20*np.log10(max(1e-8,float(np.sqrt(np.mean(w*w))))),2)
 start=len(a); end=start+len(pause)
 z=v[:n]
 return dict(seconds=round(len(v)/rate,3), quiet_rms=rms(z[:start]), pause_rms=rms(z[start+int(.2*rate):end-int(.2*rate)]), loud_rms=rms(z[end:]), peak=round(20*np.log10(max(1e-8,float(np.max(np.abs(z))))),2), clipped=int(np.sum(np.abs(z)>=1.0)))
pipelines={
 "original":"anull",
 "static+limiter":"volume=4dB,alimiter=limit=0.891:level=0:latency=1",
 "ebu_one_pass":"loudnorm=I=-16:LRA=11:TP=-1.0",
 "conservative_cleanup":enhance,
}
for name, chain in pipelines.items():
 t=time.monotonic()
 v=render("-f","f32le","-ar","48000","-ac","1","-i","-","-af",chain,source=noisy.tobytes())
 print(name,json.dumps(stats(v)),"wall",round(time.monotonic()-t,3))
