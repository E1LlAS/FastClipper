# Benchmark only synthetic Russian queries; requires local Ollama with bge-m3 already installed.
import json,urllib.request,math,time
cases=[
("момент где стример испугался паука","Паук на стене, он вздрогнул!",True),
("момент где стример испугался паука","В темноте было жутко",False),
("момент где стример испугался паука","Паук рядом. Не страшно.",False),
("западный мост","У западного завода",False),
("западный мост","Западный мост впереди",True),
("матч выиграли","Мы не выиграли матч",False),
("матч выиграли","Мы победили в матче",True),
("не выиграли матч","Мы не выиграли матч",True),
("не выиграли матч","Мы выиграли матч",False),
("босс по имени Маления","Маления была боссом",True),
("босс по имени Маления","Радан был боссом",False),
("наконец он смеялся","На смене в диспетчерской",False),
("стример испугался","Не знаю. Испугался, конечно.",True),
("матч выиграли","Нет! Мы выиграли матч.",True)]
text=list(dict.fromkeys(x for q,c,_ in cases for x in (q,c)))
b=json.dumps({"model":"bge-m3:latest","input":text}).encode()
t=time.monotonic()
req=urllib.request.Request("http://127.0.0.1:11434/api/embed",b,{"Content-Type":"application/json"})
with urllib.request.urlopen(req,timeout=120) as r:
    out=json.load(r)
vectors=dict(zip(text,out["embeddings"],strict=True))
rows=[]
for q,c,y in cases:
    a,z=vectors[q],vectors[c]
    s=sum(x*w for x,w in zip(a,z))/math.sqrt(sum(x*x for x in a)*sum(x*x for x in z))
    rows.append((s,y))
    print(f"{s:.4f}\t{int(y)}\t{q}\t{c}")
print("real model",out["model"],"seconds",round(time.monotonic()-t,2),"vectors",len(vectors),"dimensions",len(next(iter(vectors.values()))))
for cut in (0.43,0.50,0.60,0.65,0.70,0.75,0.80):
    print("threshold",cut,"correct",sum((s>=cut)==y for s,y in rows),"of",len(rows),"TP",sum(s>=cut and y for s,y in rows),"FP",sum(s>=cut and not y for s,y in rows))
