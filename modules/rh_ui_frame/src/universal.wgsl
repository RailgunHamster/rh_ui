// Universal UI vector glyphs. Same packed curves and stem bands as ui_vector_text.slang.
// Origin: RHEngine's Slug (Eric Lengyel / HarfBuzz GPU) symmetric band evaluation.
struct Glyph {
    rect:vec4f, em_uv:vec4f, top:vec4f, bottom:vec4f,
    packed_info:vec4u, params:vec4f, clip:vec4f, transform:mat4x4f,
};
struct View { size:vec2f, origin:vec2f }
@group(0) @binding(0) var<uniform> view:View;
@group(0) @binding(1) var<storage, read> glyphs:array<Glyph>;
@group(0) @binding(2) var<storage, read> atlas:array<vec2u>;

struct Out {
    @builtin(position) pos:vec4f,
    @location(0) uv:vec2f,
    @location(1) local:vec2f,
    @location(2) screen:vec2f,
    @location(3) @interpolate(flat) idx:u32,
    @location(4) @interpolate(flat) lo0:vec4f,
    @location(5) @interpolate(flat) lo1:vec4f,
    @location(6) @interpolate(flat) hi0:vec4f,
    @location(7) @interpolate(flat) hi1:vec4f,
    @location(8) @interpolate(flat) sl0:vec4f,
    @location(9) @interpolate(flat) sl1:vec4f,
    @location(10) @interpolate(flat) tail:vec4f,
}
fn fetch(n:i32)->vec4i {
    let raw=atlas[n];
    return bitcast<vec4i>(vec4u(raw.x<<16u,raw.x,raw.y<<16u,raw.y)) >> vec4u(16u);
}
const quad=array<vec2f,6>(vec2f(0,0),vec2f(1,0),vec2f(1,1),vec2f(0,0),vec2f(1,1),vec2f(0,1));
fn project(p:vec2f,m:mat4x4f)->vec2f {
    let h=m*vec4f(p,0.,1.);
    return h.xy/select(1.,h.w,abs(h.w)>1e-5);
}
fn ndc(p:vec2f)->vec4f {
    // Vulkan target uses a positive-height viewport. WebGPU clip space has the opposite Y.
    return vec4f((p-view.origin)/view.size*vec2f(2.,-2.)+vec2f(-1.,1.),0.,1.);
}
@vertex fn glyph_vertex(@builtin(vertex_index) v:u32,@builtin(instance_index) id:u32)->Out {
    let g=glyphs[id];
    var o:Out;
    o.idx=id;
    o.local=quad[v];
    o.uv=mix(g.em_uv.xy,g.em_uv.zw,o.local);
    o.screen=project(mix(g.rect.xy,g.rect.zw,o.local),g.transform);
    o.pos=ndc(o.screen);
    let em=f32(g.packed_info.w>>16u);
    let px=max(1.,f32(g.packed_info.w&65535u)/256.);
    o.tail.w=px;
    let strength=smoothstep(8.,10.5,px)*(1.-smoothstep(11.,22.,px));
    if (g.packed_info.y&1u)!=0u && g.packed_info.z!=0u && g.em_uv.y>g.em_uv.w && em>=1. && strength>0. {
        var stems:array<vec2f,9>;
        for(var i=0;i<4;i++){
            let pair=vec4f(fetch(i32(g.packed_info.z)-1+i))*(px/8192.);
            stems[2*i]=pair.xy;
            stems[2*i+1]=pair.zw;
        }
        var last=0.; var adjust=0.;
        let s=em/px;
        for(var j=0;j<8;j++){
            let e=stems[j];
            let next=stems[j+1];
            if e.y<=e.x {break;}
            let left=select(e.x-last,1.5,j==0);
            let right=select(1.5,next.x-e.y,next.y>next.x);
            let f=fract((e.x+e.y)*0.5);
            let lim=min(0.37,0.32*min(left,right));
            let d=clamp(clamp(0.5-f,-2.*(1.-f),2.*f),-lim,lim)*strength*(1.-smoothstep(1.12,1.68,e.y-e.x));
            let lo=(e.x-left+adjust)*s;
            let hi=(e.x+d)*s;
            let slope=(d-adjust)/max(left+d-adjust,1e-5);
            if j<4 {o.lo0[j]=lo;o.hi0[j]=hi;o.sl0[j]=slope;}
            else {o.lo1[j-4]=lo;o.hi1[j-4]=hi;o.sl1[j-4]=slope;}
            last=e.y; adjust=d;
        }
        o.tail=vec4f((last+adjust)*s,(last+1.5)*s,-adjust/max(1.5-adjust,1e-5),px);
    }
    return o;
}
fn undo(y:f32,o:Out)->f32 {
    let t=vec4f(y);
    return y-(dot(clamp(t,o.lo0,o.hi0)-o.lo0,o.sl0)+dot(clamp(t,o.lo1,o.hi1)-o.lo1,o.sl1)
        +(clamp(y,o.tail.x,o.tail.y)-o.tail.x)*o.tail.z);
}
fn roots(a:vec2f,b:vec2f,p:vec2f)->vec2f {
    var t:vec2f;
    if a.y==0. {
        t=vec2f(p.y*(0.5/b.y));
    } else {
        let d=sqrt(max(b.y*b.y-a.y*p.y,0.));
        t=(vec2f(b.y)+vec2f(-d,d))*(1./a.y);
    }
    return (a.x*t-vec2f(b.x*2.))*t+vec2f(p.x);
}
// Evaluating the vertical winding is a coordinate swap and a sign reversal.
fn ray(p:vec2f,scale:f32,base:i32,band:vec4i,vertical:bool)->vec2f {
    let left=p.x<f32(band.w)*0.25;
    let data=base+select(band.y,band.z,left)+32768;
    var sum=0.;var weight=0.;
    for(var k=0;k<band.x;k++){
        let offset=base+fetch(data+k).x+32768;
        let ab=vec4f(fetch(offset))*0.25;
        let c=vec2f(fetch(offset+1).xy)*0.25;
        let q=select(ab,ab.yxwz,vertical);
        let end=select(c,c.yx,vertical);
        let start=q.xy-p;let mid=q.zw-p;let finish=end-p;
        if left && min(min(start.x,mid.x),finish.x)*scale>0.5 {break;}
        if !left && max(max(start.x,mid.x),finish.x)*scale< -0.5 {break;}
        let signs=bitcast<vec3u>(vec3f(start.y,mid.y,finish.y))>>vec3u(31u);
        let code=(0x2e74u>>(signs.x+2u*signs.y+4u*signs.z))&257u;
        if code==0u {continue;}
        let r=roots(q.xy-2.*q.zw+end,q.xy-q.zw,start)*scale;
        let cov=saturate(vec2f(0.5)+select(r,-r,left));
        let edge=saturate(vec2f(1.)-abs(r)*2.);
        if (code&1u)!=0u {sum+=cov.x;weight=max(weight,edge.x);}
        if code>1u {sum-=cov.y;weight=max(weight,edge.y);}
    }
    return vec2f(select(sum,-sum,left!=vertical),weight);
}
fn coverage(p:vec2f,pp:vec2f,base:i32)->f32 {
    let ext=vec4f(fetch(base))*0.25;
    let counts=fetch(base+1).yx;
    let index=clamp(vec2i((p-ext.xy)*(vec2f(counts)/max(ext.zw-ext.xy,vec2f(1./65536.)))),vec2i(0),counts-vec2i(1));
    let x=ray(p,pp.x,base,fetch(base+2+index.y),false);
    let y=ray(p.yx,pp.y,base,fetch(base+2+counts.y+index.x),true);
    return saturate(max(abs(x.x*x.y+y.x*y.y)/max(x.y+y.y,1./65536.),min(abs(x.x),abs(y.x))));
}
fn linear(c:f32)->f32 {
    return select(pow((saturate(c)+0.055)/1.055,2.4),saturate(c)/12.92,c<=0.04045);
}
fn srgb(c:f32)->f32 {
    return select(1.055*pow(saturate(c),1./2.4)-0.055,saturate(c)*12.92,c<=0.0031308);
}
fn ink(cov:f32,fg:vec3f,px:f32,bold:bool)->f32 {
    let lum=dot(saturate(fg),vec3f(0.2126,0.7152,0.0722));
    let bg=mix(0.98,0.12,smoothstep(0.28,0.68,lum));
    let dif=lum-bg;
    let small=1.-smoothstep(10.,30.,px);
    let power=mix(mix(0.76,0.45,small),mix(1.02,1.15,small),smoothstep(-0.35,0.35,dif))*select(1.,0.8,bold);
    let a=pow(max(cov,1e-6),power);
    let color=srgb(mix(linear(bg),linear(lum),a));
    return mix(a,saturate((color-bg)/select(min(dif,-0.12),max(dif,0.12),dif>=0.)),smoothstep(0.12,0.28,abs(dif)));
}
@fragment fn glyph_fragment(o:Out)->@location(0) vec4f {
    let fw=max(fwidth(o.uv),vec2f(1e-5));
    let g=glyphs[o.idx];
    if any(o.screen<g.clip.xy) || any(o.screen>g.clip.zw){discard;}
    let delta=fw*0.25;
    let a=undo(o.uv.y+delta.y,o);
    let b=undo(o.uv.y-delta.y,o);
    let x=o.uv.x+delta.x;let y=o.uv.x-delta.x;
    let pp=vec2f(2.)/fw;let loc=i32(g.packed_info.x);
    let cov=0.25*(coverage(vec2f(x,a),pp,loc)+coverage(vec2f(y,b),pp,loc)
        +coverage(vec2f(y,a),pp,loc)+coverage(vec2f(x,b),pp,loc));
    if cov<=0.002 {discard;}
    let col=mix(g.top,g.bottom,o.local.y);
    let alpha=ink(cov,col.rgb,o.tail.w,(g.packed_info.y&2u)!=0u)*col.a;
    if alpha<=0.002 {discard;}
    return vec4f(col.rgb*max(g.params.x,1.),alpha);
}
// UiSdfInstance from Universal UI. Flat panels, opaque or alpha fills and optional single-color borders.
struct Panel {
    rect:vec4f, radii:vec4f, color:vec4f, color1:vec4f, border:vec4f, shadow:vec4f,
    shape:vec4f, grad:vec4f, fx:vec4f, material:vec4f, comp:vec4f, clip:vec4f,
    transform:mat4x4f, color2:vec4f, border1:vec4f, optical:vec4f
}
@group(0) @binding(3) var<storage, read> panels:array<Panel>;
struct BoxOut {
    @builtin(position) pos:vec4f,
    @location(0) local:vec2f,
    @location(1) screen:vec2f,
    @location(2) @interpolate(flat) idx:u32
}
@vertex fn panel_vertex(@builtin(vertex_index) v:u32,@builtin(instance_index) id:u32)->BoxOut {
    let p=panels[id];
    var o:BoxOut;
    o.idx=id;
    o.local=mix(vec2f(-2.),p.rect.zw+vec2f(2.),quad[v]);
    o.screen=project(o.local+p.rect.xy,p.transform);
    o.pos=ndc(o.screen);
    return o;
}
@fragment fn panel_fragment(o:BoxOut)->@location(0) vec4f {
    let p=panels[o.idx];
    let half_size=p.rect.zw*0.5;
    let pt=o.local-half_size;
    let rr=select(p.radii.xy,p.radii.wz,pt.y>=0.);
    let r=clamp(select(rr.x,rr.y,pt.x>=0.),0.,min(half_size.x,half_size.y));
    let q=abs(pt)-half_size+vec2f(r);
    let sd=min(max(q.x,q.y),0.)+length(max(q,vec2f(0.)))-r;
    let aa=max(0.15,fwidth(sd))*0.5;
    if any(o.screen<p.clip.xy)||any(o.screen>p.clip.zw){discard;}
    let a=(1.-smoothstep(-aa,aa,sd))*p.comp.y;
    var color=p.color;
    if p.shape.x>0. {color=mix(color,p.border,smoothstep(-aa,aa,sd+p.shape.x));}
    return vec4f(color.rgb,color.a*a);
}
