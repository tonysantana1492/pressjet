"""Private (anonymous) memory and page cache of one render, against pages with a photo each.

Uses the documents and container setup of image_memory.py and samples the container's cgroup
memory.stat every 3 ms: `anon` is the processes' private memory, `file` the page cache of the
spooled request and answer, which the kernel reclaims under pressure.

    python3 bench/image-memory/private_memory.py /path/to/pressjet 1,50,100,200,500
"""
import os
import json, sys, threading, time, subprocess
binary=sys.argv[1]; sizes=[int(x) for x in sys.argv[2].split(',')]
sys.argv=[sys.argv[0], 'local:'+binary]
exec((__import__('pathlib').Path(__file__).parent / 'image_memory.py').read_text().split('cache = {}')[0])
cache={}
for n in sizes:
    start(); group=container_group(NAME)
    post(json.dumps(doc(1, True, cache)).encode())
    body=json.dumps(doc(n, True, cache)).encode()
    res=[]
    for _ in range(3):
        peak={'current':0,'anon':0,'file':0}; stop=False
        def poll():
            while not stop:
                st=dict(l.split() for l in open(group/'memory.stat'))
                cur=int(open(group/'memory.current').read())
                peak['current']=max(peak['current'],cur); peak['anon']=max(peak['anon'],int(st['anon'])); peak['file']=max(peak['file'],int(st['file']))
                time.sleep(0.003)
        th=threading.Thread(target=poll); th.start(); t=time.time()
        status,pdf=post(body); ms=(time.time()-t)*1000; stop=True; th.join()
        res.append((peak['anon'],peak['current'],peak['file'],ms,status,len(pdf)))
    res.sort(); a,c,f,ms,st,pl=res[1]
    print(json.dumps({"pages":n,"status":st,"pdf_mib":round(pl/2**20,2),"anon_peak_mib":round(a/2**20,1),"current_peak_mib":round(c/2**20,1),"file_peak_mib":round(f/2**20,1),"ms":round(ms)}))
    subprocess.run(["docker","rm","-f",NAME],capture_output=True)
