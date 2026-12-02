"""本物の pty で動かし、届いた順のバイト列を、時刻つきで残す。 ptyrun.py out.json TERM cols rows keys(JSON: [[秒, 文字]...]) 合計秒 -- cmd..."""
import json,os,pty,sys,time,select,struct,fcntl,termios,base64
out,term,cols,rows,keys,total=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]),json.loads(sys.argv[5]),float(sys.argv[6]); cmd=sys.argv[8:]
pid,fd=pty.fork()
if pid==0:
    os.environ.update(TERM=term,LANG='ja_JP.UTF-8',COLORTERM='truecolor'); time.sleep(.2); os.execvp(cmd[0],cmd)
fcntl.ioctl(fd,termios.TIOCSWINSZ,struct.pack('HHHH',rows,cols,0,0))
t0=time.time(); log=[]
while time.time()-t0<total:
    while keys and time.time()-t0>=keys[0][0]: os.write(fd,keys.pop(0)[1].encode())
    r,_,_=select.select([fd],[],[],.02)
    if r:
        try: d=os.read(fd,65536)
        except OSError: break
        if not d: break
        if b'\x1b[6n' in d: os.write(fd,b'\x1b[1;2R')
        log.append([round(time.time()-t0,3),base64.b64encode(d).decode()])
try: os.kill(pid,9)
except OSError: pass
json.dump({'cols':cols,'rows':rows,'log':log},open(out,'w')); print(len(log),sum(len(base64.b64decode(b)) for _,b in log),'bytes')
