"""The skies of the weather card, out of CC0 panoramas of Poly Haven."""
import os, sys; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
WORK=os.environ['SCENES_WORK']+'/'
from view import *
from scipy.ndimage import gaussian_filter, map_coordinates
P=WORK+'pano/'; OUT=WORK+'sky/'
S=(1456,760)
def get(n,*v,size=S): return view(P+n+'.jpg',*v,size=size)
def blur(a,s): return gaussian_filter(a,(s,s,0))
def lum(a): return (a@np.array([.2126,.7152,.0722],np.float32))[...,None]
def grade(a,gamma=1,sat=1,tint=(1,1,1),lift=0,shadow=None):
    a=np.clip(a,0,1)**gamma; l=lum(a); a=l+(a-l)*sat
    if shadow is not None: a=a+(1-l)**2*np.array(shadow,np.float32)
    return np.clip(a*np.array(tint,np.float32)+lift,0,1)
def grid(a): h,w=a.shape[:2]; return np.meshgrid(np.arange(w,dtype=np.float32),np.arange(h,dtype=np.float32))
def screen(a,b): return 1-(1-np.clip(a,0,1))*(1-np.clip(b,0,1))

def rainglass(scene,seed=3,n_big=46,n_mid=420,n_small=2600,k=5.5,back=26):
    """A wet window: the scene far out of focus, and in each drop small and upside down."""
    rng=np.random.default_rng(seed); q=2
    H,W,_=scene.shape
    h,w=H*q,W*q
    height=np.zeros((h,w),np.float32); ox=np.zeros((h,w),np.float32); oy=np.zeros((h,w),np.float32); rad=np.ones((h,w),np.float32)
    def drop(cx,cy,r,stretch,wob):
        R=int(r*max(stretch,1)*1.5)+3
        x0,x1=max(0,int(cx-R)),min(w,int(cx+R)); y0,y1=max(0,int(cy-R)),min(h,int(cy+R))
        if x1<=x0 or y1<=y0: return
        x,y=np.meshgrid(np.arange(x0,x1)-cx,np.arange(y0,y1)-cy); y=y/stretch
        # heavier below
        x=x*(1+0.22*np.clip(-y/r,-1,1)*(stretch>1.05))
        a=np.arctan2(y,x); rr=r*(1+wob[0]*np.sin(2*a+wob[1])+wob[2]*np.sin(3*a+wob[3]))
        d=np.hypot(x,y)/rr; m=d<1
        b=(slice(y0,y1),slice(x0,x1)); hh=np.sqrt(np.clip(1-d**2,0,1))
        m&=hh*r>height[b]*0.6
        height[b][m]=(hh*r)[m]; ox[b][m]=(x/rr)[m]; oy[b][m]=(y*1.0/rr)[m]; rad[b][m]=r
    def wob(s): return (rng.uniform(0,s),rng.uniform(0,6.3),rng.uniform(0,s*.7),rng.uniform(0,6.3))
    for _ in range(n_small): drop(rng.uniform(0,w),rng.uniform(0,h),rng.uniform(1.6,4.2)*q/1.6,1,wob(.1))
    for _ in range(n_mid): drop(rng.uniform(0,w),rng.uniform(0,h),rng.gamma(3,1.7)*q/1.6+3,rng.uniform(1,1.25),wob(.13))
    for _ in range(n_big):
        cx,cy,r=rng.uniform(0,w),rng.uniform(0,h),rng.uniform(9,19)*q
        if rng.random()<.38: # it ran down and left a string behind
            L=rng.uniform(80,330)*q; y=cy-r
            clear=slice(max(0,int(cy-L)),max(0,int(cy))),slice(max(0,int(cx-r*.7)),int(cx+r*.7))
            height[clear]=0
            while y>cy-L:
                rr=r*rng.uniform(.1,.36); y-=rr*rng.uniform(2.2,6); drop(cx+rng.normal(0,r*.12),y,rr,rng.uniform(1.1,1.9),wob(.14))
        drop(cx,cy,r,rng.uniform(1.08,1.4),wob(.12))
    big=np.repeat(np.repeat(blur(scene,back),q,0),q,1) if False else None
    from PIL import Image as I
    def up(a): return np.stack([np.asarray(I.fromarray(a[...,c]).resize((w,h),I.BICUBIC)) for c in range(3)],-1)
    bg=up(blur(scene,back)); sharp=blur(scene,2.2)
    x,y=np.meshgrid(np.arange(w,dtype=np.float32),np.arange(h,dtype=np.float32))
    m=height>0
    bend=(ox**2+oy**2)
    span=np.clip(rad/q*k*2.2,60,330)*(1+.7*bend)
    sx=np.clip(x/q-ox*span,0,W-1); sy=np.clip(H*.52+(y/q-H*.52)*.35-oy*span*1.15,0,H-1)
    ref=np.stack([map_coordinates(sharp[...,c],[sy,sx],order=1) for c in range(3)],-1)
    d=np.sqrt(np.clip(bend,0,1))[...,None]
    ref=ref*(1.12-.75*d**5)
    # a little light from above on the upper rim, none of it a dot
    ref+= (np.clip(-oy*.9-ox*.35,0,1)[...,None]**3)*(d**3)*.16
    ref+= (np.exp(-(((ox+.34)**2+(oy+.42)**2)/.012))*(rad>7*q))[...,None]*.55
    soft=gaussian_filter(m.astype(np.float32),1.0)[...,None]
    shade=gaussian_filter(np.roll(m.astype(np.float32),int(3*q),0),3*q)[...,None]
    out=bg*(1-.22*shade)
    out=out*(1-soft)+ref*soft
    out=np.clip(out,0,1)
    return np.stack([np.asarray(I.fromarray(out[...,c]).resize((W,H),I.LANCZOS)) for c in range(3)],-1)

def bokeh(a,spots,soft=1.2):
    x,y=grid(a); add=np.zeros_like(a)
    for cx,cy,r,c,s in spots:
        d=np.hypot(x-cx,y-cy)
        disc=np.clip((r-d)/soft+.5,0,1)*(.72+.28*np.clip(d/r,0,1)**4)
        add=screen(add,disc[...,None]*np.array(c,np.float32)*s)
    return screen(a,add)

def flakes(a,seed=5,n=520):
    rng=np.random.default_rng(seed); x,y=grid(a); H,W,_=a.shape; add=np.zeros((H,W),np.float32)
    for _ in range(n):
        near=rng.random()**5; r=1.1+near*15; s=(.95-near*.72)*rng.uniform(.5,1)
        cx,cy=rng.uniform(0,W),rng.uniform(0,H); R=int(r*1.8)+3
        b=(slice(max(0,int(cy-R)),int(cy+R)),slice(max(0,int(cx-R)),int(cx+R)))
        xx,yy=x[b]-cx,y[b]-cy; xx=xx+yy*.35
        d=np.hypot(xx,yy); add[b]=np.maximum(add[b],np.clip((r-d)/(1+near*9)+.5,0,1)*s)
    return screen(a,add[...,None]*np.array([.96,.98,1],np.float32))

def near_blur(a):
    # sharp on the right, out of focus where the words stand
    x,y=grid(a); H,W,_=a.shape; m=np.clip(1.25-x/W*1.5,0,1)[...,None]
    soft=gaussian_filter(a,(14,14,0)); return a*(1-m)+soft*m

def bolt(a,start,end,seed=1,bright=1.0):
    rng=np.random.default_rng(seed); H,W,_=a.shape; core=np.zeros((H*2,W*2),np.float32)
    from PIL import Image as I, ImageDraw
    im=I.new('L',(W*2,H*2)); d=ImageDraw.Draw(im)
    def path(p,q,rough):
        pts=[np.array(p,float),np.array(q,float)]
        while np.hypot(*(pts[1]-pts[0]))>7:
            new=[pts[0]]
            for u,v in zip(pts,pts[1:]):
                L=np.hypot(*(v-u)); n=np.array([-(v-u)[1],(v-u)[0]])/max(L,1e-6)
                new+= [(u+v)/2+n*rng.normal(0,L*rough),v]
            pts=new
        return pts
    def draw(p,q,width,level,depth):
        pts=path(p,q,.115)
        N=len(pts)
        for i,(u,v) in enumerate(zip(pts,pts[1:])):
            t=i/N; ww=max(1,width*(1-.55*t)); d.line([tuple(u*2),tuple(v*2)],fill=int(level*(1-.35*t*(depth>0))),width=int(round(ww)))
            if depth<2 and rng.random()<(.05 if depth==0 else .03) and t<.85:
                L=np.hypot(q[0]-p[0],q[1]-p[1])*rng.uniform(.16,.42)*(1-t*.6); an=np.arctan2(q[1]-p[1],q[0]-p[0])+rng.choice([-1,1])*rng.uniform(.35,.85)
                draw(u,(u[0]+np.cos(an)*L,u[1]+np.sin(an)*L),max(1,ww*.45),level*.62,depth+1)
    draw(start,end,5,255,0)
    core=np.asarray(im.resize((W,H),I.LANCZOS),np.float32)/255
    g=core*1.0; glow=gaussian_filter(core,3)*2.2; wide=gaussian_filter(core,16)*5; far=gaussian_filter(core,75)*13
    tint=lambda m,c: np.clip(m,0,1)[...,None]*np.array(c,np.float32)
    lit=a*(1+tint(far,(1.7,1.6,2.3))*1.0)
    out=screen(lit,tint(far,(.30,.26,.52))*.75); out=screen(out,tint(wide,(.55,.5,.95))*.5)
    out=screen(out,tint(glow,(.82,.8,1))); return screen(out,tint(g*1.4,(1,1,1)))

def make():
    r={}
    a=get('kloofendal_43d_clear_puresky',4,33,74); r['sun']=grade(a,2.0,1.55,(.93,1.0,1.1))
    a=get('kloofendal_48d_partly_cloudy_puresky',-41,24,68); r['partly']=grade(a,1.35,1.2,(.95,1,1.05))
    a=get('cedar_bridge',-14,27,72); r['cloud']=grade(a,1.5,.95,(.86,.97,1.12))
    a=get('overcast_soil_puresky',150,17,80); a=grade(a,2.1,1.0,(.86,.92,1.5)); r['storm']=bolt(a,(1030,-20),(940,560),seed=23)
    a=get('snowy_park_01',101,16,74); a=grade(a,1.3,.85,(.80,.92,1.08)); r['snow']=flakes(near_blur(gaussian_filter(a,(1.5,1.5,0))))
    a=get('rogland_clear_night',-24,33,74); r['night']=grade(a,1.5,1.35,(.72,.92,1.55),shadow=(0,.01,.05))
    a=get('solitude_night',-141,28,74); r['nightcloud']=grade(a,1.7,1.0,(.78,.86,1.12))
    a=get('misty_pines',-74,14,72); r['fog']=near_blur(grade(a,1.55,.7,(.84,.96,1.03)))
    a=get('belfast_sunset_puresky',-4,16,78); r['dusk']=grade(a,1.6,1.25,(1.02,.96,1.06))
    # rain, day: a gray sky over a dark street with the lights of cars
    a=get('overcast_soil_puresky',20,12,80); a=grade(a,1.25,.8,(.78,.98,1.16)); x,y=grid(a)
    ground=np.clip((y-S[1]*.6)/(S[1]*.1),0,1)[...,None]
    rng=np.random.default_rng(8)
    sky_line=S[1]*.6-60*np.interp(np.arange(S[0]),np.arange(0,S[0]+90,90),rng.uniform(.1,1.6,S[0]//90+2)) 
    city=np.clip((y-sky_line[None,:])/3,0,1)[...,None]
    a=a*(1-city*.72)+city*np.array([.02,.045,.06])
    cols=[(1,.62,.22),(1,.75,.42),(1,.25,.16),(.95,.93,.85),(1,.55,.2),(.35,.85,.75)]
    sp=[(rng.uniform(0,S[0]),rng.normal(S[1]*.63,38),rng.uniform(12,34),cols[rng.integers(len(cols))],rng.uniform(.35,.95)) for _ in range(46)]
    a=bokeh(a,sp); a=np.where(y[...,None]>S[1]*.7,a*.9+.1*a[::-1],a)
    r['rain']=grade(rainglass(a),1.12,1.12)
    # rain, night
    a=get('vignaioli_night',-6,4,86); a=grade(a,2.5,1.2,(.72,.70,1.0)); y=grid(a)[1]; a=a*np.clip(1.15-.6*np.abs(y/S[1]-.5),0,1)[...,None]
    r['rainnight']=grade(rainglass(a,seed=9),1.15,1.1)
    return r
if __name__=='__main__':
    only=sys.argv[1:]
    for k,v in make().items():
        if not only or k in only: save(v,OUT+k+'.jpg',93)
