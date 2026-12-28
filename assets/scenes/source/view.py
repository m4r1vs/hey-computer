"""Rectilinear views out of equirectangular panoramas."""
import numpy as np
from PIL import Image
Image.MAX_IMAGE_PIXELS=None
_cache={}
def pano(path,w=8192):
    if path not in _cache:
        im=Image.open(path).convert('RGB')
        if im.width>w: im=im.resize((w,w//2),Image.LANCZOS)
        _cache[path]=np.asarray(im,dtype=np.float32)/255
    return _cache[path]
def view(path,yaw,pitch,fov,size=(1456,660),roll=0):
    from scipy.ndimage import map_coordinates
    p=pano(path); H,W,_=p.shape; w,h=size
    f=w/2/np.tan(np.radians(fov)/2)
    x,y=np.meshgrid(np.arange(w)-w/2+.5,np.arange(h)-h/2+.5)
    r=np.radians(roll); x,y=x*np.cos(r)-y*np.sin(r),x*np.sin(r)+y*np.cos(r)
    z=np.full_like(x,f); a=np.radians(pitch)
    y2=y*np.cos(a)-z*np.sin(a); z2=y*np.sin(a)+z*np.cos(a)
    lon=np.arctan2(x,z2)+np.radians(yaw); lat=np.arctan2(-y2,np.hypot(x,z2))
    u=(lon/(2*np.pi)+.5)%1*W-.5; v=np.clip((.5-lat/np.pi)*H-.5,0,H-1)
    return np.stack([map_coordinates(p[...,c],[v,u],order=1,mode='grid-wrap') for c in range(3)],-1)
def save(a,path,q=92): Image.fromarray((np.clip(a,0,1)*255+.5).astype('uint8')).save(path,quality=q)
