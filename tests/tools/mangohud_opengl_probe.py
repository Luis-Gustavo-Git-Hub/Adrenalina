"""Manual capture probe: renders OpenGL via a surfaceless EGL pbuffer for 34 s.
Requires libEGL.so.1 and libGL.so.1; no window, Steam process or game is opened.
Load the installed libMangoHud_opengl.so with LD_PRELOAD and set MANGOHUD=1,
LIBGL_ALWAYS_SOFTWARE=1 and MANGOHUD_CONFIG containing output_folder,
autostart_log=1,log_interval=100,fps,frametime,alpha=0,background_alpha=0.
Create a dedicated temporary output folder beforehand; never use player logs.
This script generated tests/fixtures/mangohud/real_opengl_084.csv.
"""
import ctypes as C
import time
E=C.CDLL('libEGL.so.1', mode=C.RTLD_GLOBAL)
G=C.CDLL('libGL.so.1', mode=C.RTLD_GLOBAL)
P=C.CDLL(None)
def bind(lib,name,restype,args):
    f=getattr(lib,name); f.restype=restype; f.argtypes=args; return f
void=C.c_void_p; integer=C.c_int; ptr=C.POINTER(integer)
getaddr=bind(E,'eglGetProcAddress',void,[C.c_char_p])
getdisplay=C.CFUNCTYPE(void,C.c_uint,void,ptr)(getaddr(b'eglGetPlatformDisplayEXT'))
display=getdisplay(0x31DD,None,None)
initialize=bind(E,'eglInitialize',C.c_uint,[void,ptr,ptr])
a,b=integer(),integer()
assert initialize(display,C.byref(a),C.byref(b)), 'eglInitialize failed'
bind(E,'eglBindAPI',C.c_uint,[C.c_uint])(0x30A2)
attrs=(integer*11)(0x3033,1,0x3040,8,0x3024,8,0x3023,8,0x3022,8,0x3038)
config=void(); count=integer()
assert bind(E,'eglChooseConfig',C.c_uint,[void,ptr,C.POINTER(void),integer,ptr])(display,attrs,C.byref(config),1,C.byref(count)) and count.value
context=bind(E,'eglCreateContext',void,[void,void,void,ptr])(display,config,None,(integer*1)(0x3038))
surface=bind(E,'eglCreatePbufferSurface',void,[void,void,ptr])(display,config,(integer*5)(0x3057,256,0x3056,256,0x3038))
assert context and surface
assert bind(E,'eglMakeCurrent',C.c_uint,[void,void,void,void])(display,surface,surface,context)
clearcolor=bind(G,'glClearColor',None,[C.c_float]*4)
clear=bind(G,'glClear',None,[C.c_uint])
finish=bind(G,'glFinish',None,[])
swap=bind(P,'eglSwapBuffers',C.c_uint,[void,void])
start=time.monotonic(); frames=0
while time.monotonic()-start < 34:
    clearcolor(0.1,0.2,0.3,1); clear(0x4000); finish(); assert swap(display,surface)
    frames+=1; time.sleep(0.016)
print('Rendered frames:',frames,flush=True)
