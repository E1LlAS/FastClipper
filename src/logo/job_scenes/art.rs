use super::*;
mod motion;

pub(super) fn acting(scene:Scene, elapsed:f32) -> Option<Acting> { motion::acting(scene,elapsed) }

pub(super) fn draw_scene(painter:&Painter,r:Rect,body:Silhouette,p:&Pal,scene:Scene,movie:Option<&playback::Frame>,elapsed:f32) {
    let size = r.width();
    let x = |a:f32,b:f32| r.center() + vec2(a,b)*size;
    let ink = Color32::from_rgb(35,32,49);
    let accent = Color32::from_rgb(209,197,255);
    let outline = if p.dark { accent } else { ink };
    let hand = mix(p.logo, Color32::WHITE, 0.18);
    let arrive = smooth(elapsed / 0.38);
    let pulse = (elapsed * 5.2).sin();
    match scene {
        Scene::Headphones => motion::headphones(painter, r, body, p, elapsed),
        Scene::Shield => {
            let c = x(0.775,0.27);
            let rise = smooth(elapsed / 0.26);
            let release = smooth((elapsed-3.54)/0.36);
            let cover = rise*(1.-release);
            activities::helper(painter,c,size*0.46,0.,cover,p.helper);
            // The same square palm glides over the assistant's eyes.
            let palm = x(0.48+0.295*cover,0.50-0.23*cover);
            motion::palm(painter, body, p, palm, size * 0.30);
        }
        Scene::Fan => motion::fan(painter, r, body, p, elapsed),
        Scene::Screening => {
            let bob = pulse*0.021;
            activities::helper(painter,x(0.80,0.22+bob),size*0.425,-0.75,0.,p.helper);
            let c = x(0.22,0.73-0.21*arrive);
            let screen = Rect::from_center_size(c,vec2(0.70,0.45)*size);
            painter.rect_filled(screen,3.,ink);
            let view = screen.shrink(1.5);
            let phase = if let Some(frame)=movie {
                painter.image(frame.texture,view,frame.uv,Color32::WHITE);
                frame.phase
            } else {
                // In Settings, show a synthetic mini-film. No export or file access.
                let phase = (elapsed*0.5).fract();
                painter.rect_filled(view,2.,Color32::from_rgb(81,89,163));
                painter.circle_filled(view.left_top()+vec2(view.width()*(0.2+0.6*phase),view.height()*0.32),size*0.052,Color32::from_rgb(255,209,94));
                painter.add(Shape::convex_polygon(vec![view.left_bottom(),view.center(),view.right_bottom()],
                    Color32::from_rgb(85,201,170),Stroke::NONE));
                phase
            };
            let bar = view.left_bottom()-vec2(0.,0.8);
            painter.line_segment([bar,bar+vec2(view.width()*phase,0.)],Stroke::new(1.1,Color32::WHITE));
            painter.rect_stroke(screen,3.,Stroke::new(1.,outline),egui::StrokeKind::Inside);
            for d in [-1.,1.] {
                paint_hand(painter,c+vec2(0.352*d,0.073)*size,size*0.65,hand,0.6,None);
            }
        }
    }
}
