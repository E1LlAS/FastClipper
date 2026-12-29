// Port of the user's LiquidGlass lab. Units are egui points; UVs are window aligned.
in vec2 pixel;
out vec4 color;
uniform sampler2D wall;
uniform vec4 viewport;    // shared with vertex stage, including the shadow gutter
uniform vec4 crop;        // top-left and reciprocal size of the cover image
uniform vec4 grade;       // wallpaper P05, light scheme, opacity, wallpaper P95
uniform vec4 box;         // center and half size in points
uniform vec4 motion;      // point influence, hold, release phase, activation
uniform vec4 pointer;     // light and contact in normalized local coordinates
uniform vec4 flow;        // delayed point, lift, response (shift, lens, inertia)
uniform vec4 dye;         // local pigment, zero alpha keeps ordinary glass
uniform vec4 settings;    // sample LOD, radius, selection or surface depth, contact shadow
uniform int kind;         // -2 panel, -1 wall, 0 field, 2 prism, 4 switch, 5 sphere, 6 thumb, 7 tab, 8 mascot, 9 notification
const vec3 one=vec3(1.);

float sat(float x){return clamp(x,0.,1.);}
float sq(float x){return x*x;}
float gauss(float x,float w){return exp(-sq(x/w));}
float spot(vec2 v,float w){return exp(-dot(v,v)/(w*w));}
float lum(vec3 c){return dot(c,vec3(.2126,.7152,.0722));}

// Readback-free lighting. Radiance always comes from the original photo;
// display exposure belongs to the resulting ray, not the environment probes.
vec3 sampleScene(vec2 p,float level){
  return textureLod(wall,(p-crop.xy)*crop.zw,max(0.,level+settings.x)).rgb;
}
// Map the actual luminance range of each photo into a reading range.
// A soft toe and shoulder keep folds visible without clipping to white or
// crushing the shadows. Chroma is bounded by the available display gamut.
vec3 displayTone(vec3 src){
  float y=lum(src);
  float mid=(grade.x+grade.w)*.5;
  float span=max(.265,grade.w-grade.x);
  float x=(y-mid)/span;
  float tone=mix(.222,.782,grade.y)+.095*(mid-.5)+.195*x*inversesqrt(1.+1.2*x*x);
  if(grade.w-grade.x<.002)tone=mix(.113,.686,grade.y)+.206*mid;
  tone=clamp(tone,mix(.108,.668,grade.y),mix(.344,.902,grade.y));
  vec3 chroma=src-y;
  float head=max(max(chroma.r,chroma.g),max(.001,chroma.b));
  float foot=max(max(-chroma.r,-chroma.g),max(.001,-chroma.b));
  float gain=min(mix(.62,.54,grade.y),.96*min(tone/foot,(1.-tone)/head));
  return vec3(tone)+chroma*gain;
}
float rectSD(vec2 p,vec2 b,float r){
  vec2 q=abs(p)-(b-r);
  return min(max(q.x,q.y),0.)+length(max(q,0.))-r;
}
vec2 outward(vec2 p,vec2 b,float r){
  vec2 q=abs(p)-b+r;
  vec2 part=max(q,0.);
  if(dot(part,part)<.00001)return q.x>q.y?vec2(sign(p.x),0.):vec2(0.,sign(p.y));
  return normalize(part)*sign(p);
}
// Compact surface displacement. No light source is attached to the pointer.
float influence(vec2 v,float radius){
  float w=sat(1.-dot(v,v)/(radius*radius));
  return w*w*w;
}
float chromaOf(vec3 c){return max(c.r,max(c.g,c.b))-min(c.r,min(c.g,c.b));}
vec3 environmentColor(vec3 light){
  float peak=max(light.r,max(light.g,light.b));
  float satWeight=smoothstep(.04,.23,chromaOf(light))*smoothstep(.07,.34,peak);
  return mix(one,light/max(.001,peak),satWeight*.91);
}
// Translate the sampled image in the direction of the pointer, not the
// controls. Inverse mapping keeps the drawn line under the moving lens.
// The signed coordinate and its damped copy are independent of widget size.
vec2 carriedScene(vec2 point, float edgePt, float over, float hold){
  if(over<.0001)return vec2(0.);
  vec2 tip=clamp(pointer.xy,vec2(-1.),vec2(1.));
  vec2 tail=clamp(flow.xy,vec2(-1.),vec2(1.));
  vec2 grab=clamp((tip-pointer.zw)*box.zw,vec2(-46.,-22.),vec2(46.,22.));
  vec2 halfSpan=box.zw;
  vec2 room=min(halfSpan*vec2(.52,.63),vec2(46.,21.));
  // Do not shear the outline or reveal a rectangular sampling boundary.
  float cushion=smoothstep(.15,clamp(min(halfSpan.x,halfSpan.y)*.65,2.,13.),edgePt);
  vec2 amount;
  if(flow.w<.5){
    // Shift: a coherent sheet. Pinch towards the rim instead of translating
    // a sprite. The initial press does not jump to the centre.
    amount=mix(tip,tail,.18)*room+.42*grab*hold;
    amount*=1.-.076*dot(point/halfSpan,point/halfSpan);
    amount*=.15+.85*cushion;
  }else if(flow.w<1.5){
    // The apex stays under the fingertip. A wider part of the same lens
    // follows the delayed sample. Its bounded slope keeps fast reversals
    // continuous, even on very wide text fields and short button caps.
    vec2 radius=min(vec2(82.,55.),max(vec2(15.),halfSpan*vec2(1.15,2.25)));
    vec2 lag=(tip-tail)*halfSpan;
    vec2 velocity=lag/radius;
    float speed2=dot(velocity,velocity);
    vec2 elastic=lag*inversesqrt(1.+.56*speed2);
    vec2 rel=point-tip*halfSpan;
    vec2 dist=rel/radius;
    float r2=dot(dist,dist);
    float shoulder=r2/(.48+r2);
    float delay=.19+.36*(1.-cushion)+.32*shoulder;
    vec2 d=rel+elastic*delay;

    // Stretch along the stroke only. A single smooth footprint prevents
    // doubled edges. At rest all velocity terms vanish, leaving the same
    // focal profile and drag gain as the original stationary lens.
    vec2 q=d/radius;
    float along=dot(q,velocity);
    float w=sat(1.-dot(q,q)+.33*along*along/(.62+speed2));
    float focus=w*w*(3.-2.*w);
    vec2 follow=mix(tip,tail,.36+.37*(1.-cushion)+.14*shoulder);
    vec2 grip=clamp((tip-pointer.zw)*halfSpan-elastic*.55,
                    vec2(-46.,-22.),vec2(46.,22.));
    vec2 pull=follow*room*.54+.32*grip*hold;
    vec2 curl=vec2(-elastic.y,elastic.x)*(.13*q.y)-elastic*(.16*q.x);
    amount=(-d*(.41+.14*hold)+pull+curl)*focus;
    amount*=.3+.7*cushion;
  }else{
    // Inertia: the core follows the cursor first, the rim lags behind.
    // The deformation decays to zero once both spring positions agree.
    vec2 lag=clamp((tip-tail)*halfSpan,vec2(-56.,-24.),vec2(56.,24.));
    vec2 follower=mix(tail,tip,.06+.36*cushion);
    vec2 d=(point-halfSpan*follower)/max(vec2(1.),halfSpan);
    vec2 drift=vec2(-lag.y,lag.x)*.18*d.y-lag*.24*d.x;
    amount=(follower*room*1.14+hold*grab*.54+drift)*(.27+.73*cushion);
  }
  vec2 limit=max(vec2(1.),min(halfSpan*.86,vec2(66.,32.)));
  return clamp(amount,-limit,limit)*over;
}
// Optical density follows the refracted wallpaper. Only its brightness
// modulates the pigment, so a blue wallpaper cannot turn a red pane purple.
vec3 stained(vec3 ray, float polish, float light){
 float scene=sat((lum(ray)-grade.x)/max(.26,grade.w-grade.x));
 float bright=step(.5,max(max(dye.r,dye.g),dye.b));
 vec3 base=mix(dye.rgb*(.957+.075*scene),dye.rgb,bright*.21);
 float sheen=mix(.013+.102*scene,.058*scene,bright)+light;
 return mix(base,one,sat(sheen+polish));
}
void main(){
 if(kind==-1){color=grade.z*vec4(displayTone(sampleScene(pixel,0.)),1.);return;}
 if(kind==-2){
   float sd=rectSD(pixel-box.xy,box.zw,settings.y);
   float aa=max(.12,.6*fwidth(sd));
   float mask=1.-smoothstep(-aa,aa,sd);
   // Enter and leave the bevel on the same ray as the bare wallpaper.
   float boundary=sat(-sd/max(1.,min(9.,settings.y)));
   vec2 norm=outward(pixel-box.xy,box.zw,settings.y);
   vec2 contact=norm*sq(4.*boundary*(1.-boundary))*mix(.92,3.8,dye.a);
   // The pane remains the wallpaper. Only its curved edge redirects light.
   vec3 ray=sampleScene(pixel-contact*(1.+settings.z),.1);
   vec3 base=displayTone(ray);
   float top=sat(dot(norm,vec2(-.54,-.84)));
   float incidence=exp(-abs(sd)*1.6);
   base=mix(base,vec3(.99),(.013+.102*top)*incidence);
   if(dye.a>0.)base=stained(ray,(.08+.39*top)*incidence,0.);
   float alpha=grade.z*mask;
   color=vec4(base*alpha,alpha);
   return;
 }
 float echo=motion.z>=0.?sin(3.141593*pow(sat(motion.z),.56))*(1.-sat(motion.z)):0.;
 float lift=sat(flow.z);
 float unit=box.w/34.;
 float night=1.-grade.y;
 vec2 b=box.zw/unit;
 float r=min(min(b.x,b.y),settings.y/unit);
 float hover=motion.x,press=motion.y,age=motion.z;
 vec2 p=(pixel-box.xy)/unit;
 vec2 cursor=pointer.xy*b;
 vec2 contact=pointer.zw*b;
 vec2 delta=p-cursor;
 vec2 radial=p-contact;
 float range=length(radial);
 vec2 direction=radial/max(.01,range);
 float pull=hover*influence(delta,29.3);
 float touch=press*influence(radial,42.);
 float wave=0.,wake=0.;
 if(age>=0.&&age<=1.){
   float far=min(64.,length(b+abs(contact)));
   float dist=range-(1.-pow(1.-age,1.72))*(far+20.);
   float strength=(1.-smoothstep(.08,.81,age))*(1.-smoothstep(27.,72.,range));
   wave=gauss(dist,13.)*strength;
   wake=gauss(dist+16.,17.)*strength;
 }
 // One analytic surface, unbroken right up to its silhouette.
 float sag=pull*1.52-touch*1.28+(wave-.48*wake)*.34;
 float de=rectSD(p,b,r)-sag;
 float aa=clamp(.63*fwidth(de),.18,3.8);
 float coverage=1.-smoothstep(-aa,aa,de);
 float depth=max(.0,-de);
 vec2 n=outward(p,b,r);
 vec2 a=p/b;
 vec2 uv=normalize(a+vec2(.00003,.000021));
 float drop=rectSD(p-vec2(.28,6.35-2.7*press+3.46*lift),b-vec2(2.4,1.7),max(.01,r-1.7))-sag;
 float below=rectSD(p-vec2(.07,1.41),b,r)-sag;
 float keySide=sat(.54+.29*uv.x+.39*uv.y);
 float shadow=((.081+.077*lift)*gauss(max(drop,0.),10.2+4.3*lift)+(.143-.041*lift)*gauss(max(0.,below),2.43+lift))*(1.-.18*press-.37*pull)*(.61+.51*keySide);
 // The cast shadow has a screen-space falloff independent of card height.
 // Reach zero along the rounded contour before the callback rectangle ends,
 // even for the 148pt source tiles, a pressed lens, or fractional DPI.
 vec2 gutter=max(vec2(1.),.5*viewport.zw-box.zw-vec2(1.));
 float reach=min(19.,min(gutter.x,gutter.y));
 float outsidePt=max(0.,rectSD(p,b,r))*unit;
 shadow*=1.-smoothstep(.17*reach,.96*reach,outsidePt);
 shadow*=settings.w*(.80+.18*grade.y);
 vec3 outside=vec3(.024)*shadow;
 if(coverage<=.0){color=grade.z*vec4(outside,shadow);return;}
 // Input wells bend the rim in the opposite direction to raised actions.
 if(kind==0||kind==4){
   float edge=1.-smoothstep(.0,kind==0?25.:11.,depth);
   // A shallow concave lens. Displacement and slope go to zero at both
   // ends of the bevel, even when the field is hundreds of points wide.
   float band=clamp(r*unit,.5,16.);
   float v=sat(depth*unit/band);
   float hollow=band*.285*sq(4.*v*(1.-v));
   float displacement=kind==0?hollow:edge*edge*unit*4.;
   vec2 drag=carriedScene(pixel-box.xy,depth*unit,hover,sat(press));
   vec3 ray=sampleScene(pixel-n*displacement-drag*(kind==0?.58:.62),.20+edge*1.35);
   vec3 base=displayTone(ray);
   float bottom=sat(.5+.5*n.y);
   float lip=exp(-depth*.83);
   bool field=kind==0;
   float relief=field?.085:.33;
   float inset=field?.011:.053;
   base=mix(base,vec3(grade.y),relief);
   base=mix(base,vec3(1.-grade.y),settings.z+inset+(field?.10:.040)*lip*bottom);
   base*=1.-(field?.053:.024)*(1.-.72*bottom)*edge;
   base+=.016*edge*bottom;
   if(dye.a>0.)base=stained(ray,lip*bottom*.10,.115+.046*hover+settings.z);
   color=grade.z*vec4(mix(outside,base,coverage),mix(shadow,1.,coverage));
   return;
 }
 // A curved dielectric with one scene lookup per wavelength. Parameters
 // normalized to the glass study (100/100/100/4/37). The direction and
 // strength of the reflected light depend on the local wallpaper.
 const float refraction=1., depthScale=1., dispersion=1., frost=.04, splay=.37;
 float selected=kind==8?.66:sat(settings.z);
 float state=sat(.87*selected+.24*hover+.17*lift+.10*press);
 float halfSide=min(box.z,box.w);
 float edge=depth*unit;
 float width=clamp(min(halfSide,r*unit+.5)*depthScale,1.,22.);
 float u=sat(1.-edge/width);
 float roundness=sq(u)*(.24+.76*u);
 // The middle magnifies gently. Ray travel rises towards the shoulder,
 // squeezing a wider section of the wallpaper into the curved edge.
 vec2 loc=pixel-box.xy;
 float sagitta=1.-sqrt(max(.001,1.-sq(.992*u)));
 vec2 carry=carriedScene(loc,edge,hover,sat(press));
 vec2 move=direction*(4.75*wave-2.95*wake)*unit-carry;
 // Long notices share the control lens, with a calmer reading area and
 // a bounded footprint so a wrapped message never magnifies a whole page.
 bool notice=kind==9;
 vec2 center=loc*(notice?.026:.105+.065*state);
 float reachPt=min(notice?43.:114.,(3.96+.93*state)*min(halfSide,width*1.25));
 vec2 dir=normalize(n+vec2(.0001)+.63*a+.08*vec2(-a.y,a.x));
 vec2 arc=dir*reachPt*(.36*sagitta+.64*sq(u)*(.38+.62*u));
 vec2 path=(arc-center*(1.-roundness))*refraction*(.89+.15*state-.29*touch);
 vec2 warped=pixel+move+path;
 // The chromatic spread is relative to the deviation, not an RGB outline.
 float edgeLOD=log2(1.+reachPt/width*sq(u)*1.61);
 float mip=log2(1.+frost*18.)+edgeLOD+(notice?.62:0.);
 vec2 split=path*dispersion*(.025+.051*roundness);
 vec3 scene=sampleScene(warped,mip);
 vec3 rgb=vec3(sampleScene(warped-split,mip).r,scene.g,sampleScene(warped+split,mip).b);
 vec3 surface=displayTone(rgb);
 // Radiance across the window, dimmer at the centre, gathers at both rims.
 vec2 probe=a*vec2(clamp(box.z*1.36,55.,121.),clamp(box.w*4.9,57.,130.));
 vec3 front=sampleScene(pixel+probe+n*32.*roundness+move,2.25);
 vec3 back=sampleScene(pixel-probe-vec2(13.,27.),2.75);
 float tilt=sat(.51+.29*a.x-.24*a.y);
 vec3 tint=mix(front,back,.12+tilt*.22+.28*roundness);
 float rangeC=lum(front-back);
 vec2 L=normalize(vec2(-.61-.37*rangeC,-.92+.19*rangeC)+.09*pointer.xy*hover);
 vec2 facing=normalize(uv*.74+n*.26+vec2(.0001));
 float alignment=dot(facing,L);
 float beam=mix(14.,2.,splay);
 float key=pow(sat(alignment),beam*.56);
 float bounce=pow(sat(-alignment),beam*.73);
 float crest=sat(key+.74*bounce);
 float rim=hover*sq(sat(1.-sq(delta.x/42.)-sq(delta.y/24.)));
 vec3 sun=environmentColor(mix(front,rgb,.42));
 float top=sat(.55-.35*a.y-.22*a.x);
 float perimeter=gauss(edge-.46,.69);
 float shoulder=gauss(edge-1.5,1.17);
 float reflection=sat(.015+.08*roundness+.04*state+.06*lift);
 surface=mix(surface,displayTone(front),reflection);
 float strength=smoothstep(.022,.20,chromaOf(tint));
 float tone=lum(surface);
 if(kind==7&&grade.w-grade.x<.002)tone+=selected*mix(.018,-.033,grade.y);
 tone+=mix(1.,-.92,grade.y)*((.009+.040*top+.038*state)*(.72+.28*strength)+.033*roundness);
 tone+=.055*rangeC*(.26+.74*u);
 if(notice)tone+=mix(-.058,.061,grade.y)*(1.-.72*roundness);
 tone=clamp(tone,mix(.075,.647,grade.y),mix(.346,.947,grade.y));
 vec3 pigment=(surface-lum(surface))*(1.+.26*strength)+(tint-lum(tint))*(.19+.22*roundness+.125*selected);
 float hi=max(.001,max(pigment.r,max(pigment.g,pigment.b)));
 float lo=max(.001,-min(pigment.r,min(pigment.g,pigment.b)));
 vec3 body=vec3(tone)+pigment*min(1.,.98*min(tone/lo,(1.-tone)/hi));
 float shine=(.052+.50*crest+.15*rim+.030*state+.12*wave+.105*echo)*perimeter;
 vec3 reflected=mix(sun,one,.39);
 float cut=.049*gauss(edge-2.48,1.32)*(.25+.75*(1.-key));
 body*=1.-cut*night;
 body=mix(body,reflected,shoulder*(.006+.090*crest+.03*hover)*mix(1.,.48,grade.y));
 vec3 spec=mix(reflected,mix(.49*sun,one,.16+.84*key),grade.y);
 body=mix(body,spec,shine);
 if(dye.a>0.){
   float activity=sat(.09*hover+.12*motion.w+.09*selected);
   body=stained(surface,shine*.92,.083+activity);
 }
 color=grade.z*vec4(mix(outside,clamp(body,0.,1.),coverage),mix(shadow,1.,coverage));
}
