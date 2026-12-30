//! Same drawing scene for real overlays, offline simulation and PNG exports.
use crate::annotate::{Draw, Layer, Measure, Painter, Rf};
use anyhow::{Result, ensure};
use std::ffi::{CString, c_char};

unsafe extern "C" {
    fn sh_text(s: *const c_char, font: f32, max_width: f32, w: *mut f32, h: *mut f32);
    fn sh_draw(commands: *const c_char, x: i32, y: i32, w: i32, h: i32, p: *mut u8) -> bool;
    fn sh_layer(slot: i32, x: i32, y: i32, w: i32, h: i32, p: *const u8);
}
pub struct D2;
impl D2 {
    pub fn new() -> Result<Self> {
        Ok(Self)
    }
    pub fn layer(&mut self, draws: &[Draw], r: Rf) -> Result<Layer> {
        let x = r[0].floor() as i32;
        let y = r[1].floor() as i32;
        let w = (r[2].ceil() as i32).saturating_sub(x).max(1);
        let h = (r[3].ceil() as i32).saturating_sub(y).max(1);
        ensure!(
            i64::from(w) * i64::from(h) <= 48_000_000,
            "Overlay too large"
        );
        let mut px = vec![0u8; w as usize * h as usize * 4];
        let json = CString::new(serde_json::to_vec(draws)?)?;
        ensure!(
            unsafe { sh_draw(json.as_ptr(), x, y, w, h, px.as_mut_ptr()) },
            "Cannot draw annotation"
        );
        Ok(Layer { x, y, w, h, px })
    }
}
impl Measure for D2 {
    fn text(&self, t: &str, font: f32, max_w: f32) -> (f32, f32) {
        let t = CString::new(t.replace('\0', " ")).unwrap();
        let (mut w, mut h) = (0., 0.);
        unsafe { sh_text(t.as_ptr(), font, max_w, &mut w, &mut h) };
        (w, h)
    }
}
pub struct Canvas(D2);
impl Canvas {
    pub fn new() -> Result<Self> {
        Ok(Self(D2::new()?))
    }
    fn paint(&mut self, slot: i32, draws: &[Draw], area: Option<Rf>) -> Result<()> {
        if let Some(a) = area.filter(|_| !draws.is_empty()) {
            let l = self.0.layer(draws, a)?;
            unsafe { sh_layer(slot, l.x, l.y, l.w, l.h, l.px.as_ptr()) }
        } else {
            unsafe { sh_layer(slot, 0, 0, 0, 0, std::ptr::null()) }
        }
        Ok(())
    }
}
impl Measure for Canvas {
    fn text(&self, t: &str, font: f32, max_w: f32) -> (f32, f32) {
        self.0.text(t, font, max_w)
    }
}
impl Painter for Canvas {
    fn show(&mut self, d: &[Draw], area: Option<Rf>) -> Result<()> {
        self.paint(0, d, area)
    }
    fn button(&mut self, d: &[Draw], area: Option<Rf>) {
        let _ = self.paint(1, d, area);
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        for slot in 0..2 {
            let _ = self.paint(slot, &[], None);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::{Look, Mark, Scene, Shape, cross, tests::SCREEN, union};
    use std::time::{Duration, Instant};

    #[test]
    fn text_is_measured_and_wraps() {
        let d = D2::new().unwrap();
        let (w1, h1) = d.text("点这里", 18.0, 500.0);
        assert!(
            (40.0..70.0).contains(&w1) && (18.0..34.0).contains(&h1),
            "{w1} {h1}"
        );
        let (w2, h2) = d.text(&"很长的一句话".repeat(20), 18.0, 300.0);
        assert!(w2 <= 300.0 && h2 > 4.0 * h1, "{w2} {h2}");
    }

    #[test]
    fn marks_are_painted_where_they_are() {
        let now = Instant::now();
        let mut d = D2::new().unwrap();
        let mut sc = Scene::default();
        let t = now + Duration::from_secs(3);
        let put = |sc: &mut Scene, id: &str, s: Shape, text: &str, plate: &str| {
            sc.put(
                Mark::new(id, s, text, Look::named("auto", plate, "auto"), SCREEN, now),
                now,
            )
        };
        put(
            &mut sc,
            "ring",
            Shape::Circle([100.0, 100.0, 200.0, 140.0]),
            "",
            "auto",
        );
        put(&mut sc, "tip", Shape::Text((40.0, 220.0)), "这里", "auto");
        put(&mut sc, "bare", Shape::Text((240.0, 220.0)), "这里", "none");
        put(
            &mut sc,
            "box",
            Shape::Box([260.0, 20.0, 380.0, 80.0]),
            "模型",
            "blue",
        );
        let draws = sc.draws(t, &d);
        let mut under = vec![255u8; 400 * 300 * 4];
        d.layer(&draws, union(&sc.areas(t, &d)).unwrap())
            .unwrap()
            .onto(&mut under, 400, (0, 0));
        let px = |x: usize, y: usize| &under[(y * 400 + x) * 4..][..4];
        assert_eq!(
            px(150, 120),
            &[255, 255, 255, 255],
            "the inside of the circle is left alone"
        );
        assert_eq!(px(5, 5), &[255, 255, 255, 255]);
        // somewhere left of the box the circle passes in violet
        let row: Vec<&[u8]> = (40..100).map(|x| px(x, 120)).collect();
        assert!(
            row.iter().any(|p| p[0] > 200 && p[1] < 150),
            "violet line crosses y=120"
        );
        let p = px(43, 232);
        assert!(p[0] < 90 && p[1] < 90, "dark plate {p:?}");
        assert_eq!(px(243, 232), &[255; 4], "no plate");
        let row: Vec<u8> = (250..290).map(|x| px(x, 240)[0]).collect();
        assert!(
            row.iter().any(|&v| v < 150) && row.contains(&255),
            "white letters with a dark edge can be read on white: {row:?}"
        );
        let p = px(265, 70);
        assert!(p[0] > 220 && p[2] < 50, "a blue box: {p:?}");
        // the same spot on a desktop whose corner is elsewhere
        let mut under = vec![255u8; 100 * 50 * 4];
        d.layer(&draws, [0.0, 0.0, 400.0, 300.0])
            .unwrap()
            .onto(&mut under, 100, (30, 210));
        assert!(under[(22 * 100 + 13) * 4] < 90);
    }

    #[test]
    fn the_closing_button_is_a_cross() {
        let mut d = D2::new().unwrap();
        let r = [10.0, 10.0, 32.0, 32.0];
        for (hot, red) in [(false, false), (true, true)] {
            let mut under = vec![0u8; 42 * 42 * 4];
            d.layer(&cross(r, hot), r)
                .unwrap()
                .onto(&mut under, 42, (0, 0));
            let px = |x: usize, y: usize| &under[(y * 42 + x) * 4..][..4];
            assert!(px(21, 21)[..3].iter().all(|&v| v > 200), "{:?}", px(21, 21));
            assert_eq!(
                px(21, 15)[2] > 200,
                red,
                "red while the mouse is on it: {:?}",
                px(21, 15)
            );
            assert_eq!(&px(11, 11)[..3], [0; 3], "round");
        }
    }
}
