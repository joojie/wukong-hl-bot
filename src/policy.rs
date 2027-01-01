use crate::vision::State;
use self::Act::*;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Act{Idle,Light,Heavy,Dodge,Heal,Immob,Cloud,Lock,Sweep,Fwd,Interact,AimL,AimR,Sprint,Left,Right,Jump,Map,Back}
#[derive(Default)]
pub struct Mem{
d:[u64;7],e:u64,r:u64,q:u64,ph:f32,pf:u8,pb:f32,wd:u64,z:u8,h:f32,
gl:u8,gs:bool,nl:bool,n:bool,sw:u8,pub a:i32,pub x:f32,pub y:f32,
an:u8,j:u8,g:f32,w:u8,xt:u64,b:u8,o:bool,f:u8,v:u8,c:u8,i:u64,l:u8,
u:u8,mt:u8,mi:u64,mr:bool,mp:bool,dq:f32,
}
fn rst(m:&mut Mem){m.v=0;m.f=0;m.w=0;}fn gd(m:&mut Mem,t:u64,d:u64,c:u64){m.r=t+d;m.xt=t+d;m.d[0]=t+c;}fn mv(m:&mut Mem,d:f32){let r=(m.a as f32).to_radians();m.x+=r.sin()*d;m.y+=r.cos()*d;}pub fn step(s:State,t:u64,m:&mut Mem)->Act{let th=if t<m.r{0.}else{s.threat};let en=t<m.e;let p=m.ph;let hp_drop=m.u==0&&s.hp>0.06&&p>s.hp+0.03;if s.hp>0.{m.ph=s.hp;}if m.h>0.&&(s.hp>m.h+0.04||s.hp<m.h-0.03){m.h=0.;}if en&&(s.focus!=m.pf||(s.boss_hp>0.05&&s.boss_hp+0.02<m.pb)||hp_drop){m.z=0;}m.pf=s.focus;if s.boss_hp>0.05{m.pb=s.boss_hp;}m.g=(m.g*0.95).max(s.world_flow);
if !en&&s.world_flow<0.08{m.w=m.w.saturating_add(1)}else{m.w=m.w.saturating_sub(2);}
if !en&&s.trail_dir!=0&&s.world_flow>=0.12{m.c=m.c.saturating_add(1)}else{m.c=m.c.saturating_sub(1);}
if !s.map_open&&(hp_drop||(t>=m.wd&&(s.boss_hp>0.05||(t>=m.q&&th>0.22)))){
if !en{m.nl=true;m.n=true;m.z=0;}
m.e=t+2400;m.u=0;m.mt=0;m.r=0;rst(m);
}
let dt=if t<m.q{0.32}else{0.26};
if !s.map_open&&t<m.e&&(th>dt||hp_drop)&&t>=m.d[1]{if s.stamina>0.15{m.d[1]=t+320;m.d[0]=if s.hp<0.40&&s.gourd{t+600}else{t+240};m.q=t+500;return Dodge;}if !s.no_mana&&th>0.34&&t>=m.d[4]{m.d[4]=t+35000;m.d[0]=t+450;m.q=t+550;return Cloud;}}
if !en&&!s.map_open&&s.prompt&&th<0.20&&t>=m.d[5]{m.j=0;m.h=0.;m.d[5]=t+1000;m.d[0]=t+if s.pl{4000}else{1500};m.r=t+500;return Interact;}
if s.menu&&t>=m.i{m.d[5]=t+6000;rst(m);if m.h>=0.{m.h=-1.;m.d[0]=t+6000;m.i=t+6000;return Interact;}m.h=0.;m.i=t+60000;gd(m,t,700,700);return Heavy;}
if t<m.d[0]{return Idle;}
if s.hp>0.&&(p>0.06||en)&&s.hp<0.40&&s.hp<=p+0.01&&s.gourd&&t>=m.d[2]&&(!en||t>=m.q){if !s.no_mana&&en{if t>=m.d[3]{m.d[3]=t+35000;m.d[0]=t+700;m.q=t+700;return Immob;}if t>=m.d[4]&&t+30000>=m.d[3]{m.d[4]=t+35000;m.d[0]=t+450;m.q=t+450;return Cloud;}}if m.h>0.{m.d[2]=t+if s.gourd_lvl>0&&s.gourd_lvl+2>=m.gl{200}else{4000};m.h=-1.;}else{m.gl=s.gourd_lvl;m.h=s.hp;m.d[2]=t+1500;m.d[0]=t+1500;m.q=t+900;return Heal;}}
if s.map_open||(m.u>0&&s.hp==0.){m.w=0;if m.u==1{m.u=2;gd(m,t,500,400);return Lock;}if m.u==2{if !s.map_open{m.mt=0;if !m.mp{m.b=3;}}else{let q=m.gs&&s.map_shrine_road_ok;if m.mp{m.mt=if s.map_shrine_road_ok{s.map_shrine_road}else{0}}else{m.mt=if q{s.map_shrine_road}else{s.map_turn.max(!s.map_sure as u8)};if m.mt==2&&s.map_shrine_ok&&s.map_shrine!=2{m.mt=s.map_shrine;}if m.mt==0&&!q{m.b=3;}}}m.u=0;m.mp=false;}gd(m,t,1600,1200);return Heavy;}
if m.u>0{m.u=0;if m.mp{m.mp=false;}else if m.mr{m.mr=false;m.b=3;}else{m.mr=true;m.b=2;}}
if !en&&m.mt>0{
m.mt-=1;m.a=(m.a+90)%360;gd(m,t,500,400);return Sweep;
}
if s.has_dot&&t>=m.d[6]&&t>=m.wd&&s.threat<0.30&&s.boss_hp<=0.05{
rst(m);
if m.an>=4||(-0.18..=0.18).contains(&s.dot_x){
m.an=0;m.j+=1;
if m.j==1{m.dq=s.dot_x;}
if m.j>=8||(m.j>=3&&m.g<0.15&&(s.dot_x-m.dq).abs()<0.02){m.d[6]=t+5000;m.j=0;}
m.r=t+360;m.d[0]=t+260;return Fwd;
}
m.an+=1;m.r=t+450;m.d[0]=t+450;
if s.dot_x< -0.14{m.a=(m.a+350)%360;return AimL;}
m.a=(m.a+10)%360;return AimR;
}
m.an=0;m.j=0;
if !en{
if s.top_lock&&t>=m.d[6]{m.d[6]=t+2000;gd(m,t,600,450);return Lock;}
if !s.gourd&&s.gourd_lvl>0&&t>=m.mi&&t>=3000{m.mi=t+60000;m.gs=true;m.mp=true;m.u=1;gd(m,t,2100,1900);return Map;}
if m.c>=8&&s.trail_dir!=0&&!s.has_dot{
m.d[0]=t+360;m.r=t+360;
if s.trail_dir<0{m.a=(m.a+350)%360;return AimL}
m.a=(m.a+10)%360;return AimR
}
if (m.v>=2||(m.v>=1&&s.trail_dir!=0))&&t>=m.xt{
let stuck=m.g<0.15||m.w>=90;
m.v=0;
if stuck{m.f=0;}
if !stuck{
m.f+=1;
if m.f>=2{m.b=0;m.l=0;}
}else if s.trail_dir==0&&m.l<4{
m.l+=1;
}else if s.trail_dir==0&&m.l<6{
m.l+=1;m.d[0]=t+480;return Jump;
}else{
m.l=0;
let k=m.b;m.b=if k>=2{0}else{k+1};
return match k{
0=>{gd(m,t,400,200);Jump}
1=>{m.o=!m.o;gd(m,t,400,200);if if s.trail_dir==0{m.o}else{(s.trail_dir<0)==m.o}{Left}else{Right}}
2=>{m.u=1;m.gs=!s.gourd;m.mp=false;m.mi=t+60000;gd(m,t,2100,1900);Map}
_=>{m.a=(m.a+120)%360;gd(m,t,1400,1050);Back}
};
}
}
mv(m,1.5);m.v+=1;m.q=t+460;m.d[0]=t+360;return Sprint;
}
if m.nl&&th<0.20{m.nl=false;m.r=t+700;m.d[0]=t+180;return Lock;}
if m.n&&(m.a<=60||m.a>=300){
m.n=false;mv(m,1.);m.r=t+380;m.d[0]=t+240;return Fwd;
}
if !s.no_mana&&!s.gourd&&s.boss_hp>0.05&&t>=m.d[3]{m.d[3]=t+35000;m.d[0]=t+700;m.q=t+700;return Immob;}
if s.boss_hp<=0.05&&m.e<t+1200{return Idle;}
if m.z>=12{m.z=0;m.e=0;m.nl=false;m.n=false;m.wd=t+6000;m.b=1;m.v=3;gd(m,t,0,320);return Lock;}
if en&&s.hp<0.40&&s.gourd&&t<m.q{return Idle;}
if s.focus>=2&&s.stamina>0.25{m.z+=1;m.d[0]=t+650;m.q=t+750;return Heavy;}
if s.stamina>0.22{m.z+=1;m.sw=m.sw.wrapping_add(1);if m.sw%3==0{m.n=true;}m.d[0]=t+280;m.q=t+550;return Light;}
Idle
}
