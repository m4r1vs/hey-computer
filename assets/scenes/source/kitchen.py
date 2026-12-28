"""Light through a window on a colored surface: for a recipe that has no photo. All drawn here."""
import os, sys; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
WORK=os.environ['SCENES_WORK']+'/'
from skies import *
from PIL import Image as I, ImageDraw
W,H=S
def light(seed=4):
    rng=np.random.default_rng(seed); q=1
    # the panes of a window, slanted
    im=I.new('L',(W,H)); d=ImageDraw.Draw(im)
    def slant(x,y): return (x+ (y-H/2)*-.62, y + (x-W/2)*.10)
    for c in range(3):
        for r in range(3):
            x0=720+c*262; y0=-120+r*330
            d.polygon([slant(x0,y0),slant(x0+232,y0),slant(x0+232,y0+296),slant(x0,y0+296)],fill=255)
    a=np.asarray(im,np.float32)/255
    a=gaussian_filter(a,11)
    # leaves of a plant between the window and the wall
    im=I.new('L',(W,H)); d=ImageDraw.Draw(im)
    def leaf(cx,cy,L,ang,w):
        t=np.linspace(0,1,24); prof=w*np.sin(np.pi*t**.8)
        px=np.concatenate([t*L,t[::-1]*L]); py=np.concatenate([prof,-prof[::-1]])+np.sin(np.concatenate([t,t[::-1]])*2)*L*.05
        c,s=np.cos(ang),np.sin(ang); d.polygon([(cx+x*c-y*s,cy+x*s+y*c) for x,y in zip(px,py)],fill=255)
    def branch(x,y,ang,n,L):
        for i in range(n):
            t=i/n; px,py=x+np.cos(ang)*t*L,y+np.sin(ang)*t*L+ (t**2)*60
            for side in(-1,1): leaf(px,py,rng.uniform(95,150)*(1-.35*t),ang+side*rng.uniform(.55,.95),rng.uniform(15,24)*(1-.25*t))
        leaf(x+np.cos(ang)*L,y+np.sin(ang)*L+60,120,ang+.2,17)
    branch(1500,60,np.radians(158),8,620); branch(1500,420,np.radians(188),7,480); branch(1240,-60,np.radians(118),6,420)
    leaves=np.asarray(im,np.float32)/255
    x,y=grid(np.zeros((H,W,3)))
    near=gaussian_filter(leaves,7); far=gaussian_filter(leaves,22); m=np.clip(x/W,0,1)
    sh=near*m+far*(1-m)
    return a*(1-.86*sh)
L=light()
def surface(dark,mid,lit,seed=1):
    rng=np.random.default_rng(seed); x,y=grid(np.zeros((H,W,3)))
    c=lambda h: np.array([(h>>16&255),(h>>8&255),h&255],np.float32)/255
    t=np.clip(.10+.62*(x/W)**1.1-.25*(y/H),0,1)[...,None]
    base=c(dark)*(1-t)+c(mid)*t
    lum=(L*np.clip((x/W-.30)*1.75,0,1)*np.clip(1.3-1.05*y/H,0,1)*.92)[...,None]
    a=base*(1-lum)+c(lit)*lum
    g=gaussian_filter(rng.normal(0,1,(H,W)),.8).astype(np.float32); p=gaussian_filter(rng.normal(0,1,(H,W)),14).astype(np.float32)
    return np.clip(a*(1+.028*g[...,None]/g.std()*1+.018*(p/p.std())[...,None]),0,1)
SC={'citrus':(0x8A3410,0xD9641C,0xFFC24A),'berry':(0x4A0F2A,0x9E2147,0xFF8C8E),'herb':(0x17372B,0x3B6B45,0xC7DC85),
'grain':(0x5A3418,0xA9692F,0xFFD79A),'cocoa':(0x2A1712,0x5E3524,0xE0A67B),'sea':(0x0F2F45,0x25688A,0xA8E0E6)}
if __name__=='__main__':
    import os; os.makedirs(WORK+'kitchen',exist_ok=True)
    for i,(k,v) in enumerate(SC.items()): save(surface(*v,seed=i),WORK+f'kitchen/{k}.jpg',90)
