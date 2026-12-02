#define GL_GLEXT_PROTOTYPES
#include <stdio.h>
#include <string.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GL/gl.h>
#include <GL/glext.h>
#include <GL/glx.h>
#include <X11/Xlib.h>
/* GLX mode (added): `t glx` makes a context with glXCreateContext on $DISPLAY; without an argument, the EGL mode of the original. */
int main(int argc, char **argv){
  if(argc>1 && !strcmp(argv[1],"glx")){
    Display *dp=XOpenDisplay(NULL); if(!dp){printf("XOpenDisplay FAILED\n");return 4;}
    int at[]={GLX_RGBA,GLX_RED_SIZE,8,GLX_GREEN_SIZE,8,GLX_BLUE_SIZE,8,None};
    XVisualInfo *vi=glXChooseVisual(dp,DefaultScreen(dp),at); if(!vi){printf("glXChooseVisual FAILED\n");return 5;}
    GLXContext gx=glXCreateContext(dp,vi,NULL,True); printf("glXCreateContext -> %s, direct=%d\n", gx?"ok":"FAILED", gx?glXIsDirect(dp,gx):-1); if(!gx)return 6;
    XSetWindowAttributes swa={0}; swa.colormap=XCreateColormap(dp,RootWindow(dp,vi->screen),vi->visual,AllocNone);
    Window w=XCreateWindow(dp,RootWindow(dp,vi->screen),0,0,4,4,0,vi->depth,InputOutput,vi->visual,CWColormap,&swa);
    if(!glXMakeCurrent(dp,w,gx)){printf("glXMakeCurrent FAILED\n");return 7;}
    printf("GLX vendor=%s\n", glXGetClientString(dp,GLX_VENDOR));
  } else {
  EGLDisplay d = eglGetPlatformDisplay(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, NULL);
  EGLint ma, mi; if(!eglInitialize(d,&ma,&mi)){printf("eglInitialize FAILED 0x%x\n", eglGetError());return 2;}
  printf("EGL %d.%d vendor=%s\n", ma, mi, eglQueryString(d, EGL_VENDOR));
  eglBindAPI(EGL_OPENGL_API);
  EGLint ca[]={EGL_SURFACE_TYPE,EGL_PBUFFER_BIT,EGL_RENDERABLE_TYPE,EGL_OPENGL_BIT,EGL_NONE}; EGLConfig c; EGLint n;
  eglChooseConfig(d,ca,&c,1,&n);
  EGLContext x = eglCreateContext(d,c,EGL_NO_CONTEXT,NULL);
  if(!eglMakeCurrent(d,EGL_NO_SURFACE,EGL_NO_SURFACE,x)){printf("makeCurrent FAILED 0x%x\n", eglGetError());return 3;}
  }
  const char *v=(const char*)glGetString(GL_VERSION); const char *r=(const char*)glGetString(GL_RENDERER);
  printf("GL_VERSION=%s\nGL_RENDERER=%s\n", v?v:"(null)", r?r:"(null)");
  GLuint t[2]={0,0}; glGenTextures(2,t); printf("glGenTextures -> %u %u\n", t[0], t[1]);
  glBindTexture(GL_TEXTURE_2D,t[0]); GLint b=-1; glGetIntegerv(GL_TEXTURE_BINDING_2D,&b); printf("bound=%d\n", b);
  GLuint fb=0; glGenFramebuffers(1,&fb); glBindFramebuffer(GL_FRAMEBUFFER,fb);
  glTexImage2D(GL_TEXTURE_2D,0,GL_RGBA8,4,4,0,GL_RGBA,GL_UNSIGNED_BYTE,NULL);
  glFramebufferTexture2D(GL_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,GL_TEXTURE_2D,t[0],0);
  printf("fb status ok=%d\n", glCheckFramebufferStatus(GL_FRAMEBUFFER)==GL_FRAMEBUFFER_COMPLETE);
  glClearColor(1,0,0,1); glClear(GL_COLOR_BUFFER_BIT); unsigned char p[4]={0}; glReadPixels(0,0,1,1,GL_RGBA,GL_UNSIGNED_BYTE,p);
  printf("pixel=%u,%u,%u,%u glGetError=0x%x\n", p[0],p[1],p[2],p[3], glGetError());
  return (p[0]==255&&p[1]==0&&p[3]==255)?0:1; }
