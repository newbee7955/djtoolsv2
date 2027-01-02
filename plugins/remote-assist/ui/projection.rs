//! GPUI gives local coordinates in logical pixels. Keep letterboxing out of
//! the control area and normalize exactly once, after applying aspect ratio.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Picture {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl Picture {
    pub(crate) fn fit(w: f32, h: f32, width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 || w <= 0. || h <= 0. || !w.is_finite() || !h.is_finite() {
            return None;
        }
        let zoom = (w / width as f32).min(h / height as f32);
        let (iw, ih) = (width as f32 * zoom, height as f32 * zoom);
        Some(Self {
            x: (w - iw) / 2.,
            y: (h - ih) / 2.,
            width: iw,
            height: ih,
        })
    }
    pub(crate) fn normalize(self, x: f32, y: f32) -> Option<(u16, u16)> {
        let (a, b) = ((x - self.x) / self.width, (y - self.y) / self.height);
        ((0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b))
            .then(|| ((a * 65535.).round() as u16, (b * 65535.).round() as u16))
    }
    #[cfg(test)]
    pub(crate) fn pointer(self, (x, y): (u16, u16)) -> (f32, f32) {
        (
            self.x + self.width * x as f32 / 65535.,
            self.y + self.height * y as f32 / 65535.,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bars_never_become_control_coordinates() {
        let wide = Picture::fit(800., 800., 1920, 1080).unwrap();
        assert_eq!(wide.normalize(400., 174.), None);
        assert_eq!(wide.normalize(400., 626.), None);
        assert_eq!(wide.normalize(0., 175.), Some((0, 0)));
        assert_eq!(wide.normalize(800., 625.), Some((65535, 65535)));
        let tall = Picture::fit(800., 800., 1080, 1920).unwrap();
        assert_eq!(tall.normalize(174., 400.), None);
        assert_eq!(tall.normalize(626., 400.), None);
        assert_eq!(tall.normalize(400., 400.), Some((32768, 32768)));
    }
    #[test]
    fn scaled_views_keep_remote_pointer_and_input_aligned() {
        for scale in [1., 1.25, 1.5, 2.] {
            let area = Picture::fit(995. * scale, 735. * scale, 2560, 1440).unwrap();
            for p in [(1, 1), (867, 3500), (30000, 65534), (65534, 3865)] {
                let (x, y) = area.pointer(p);
                assert_eq!(area.normalize(x, y), Some(p))
            }
        }
    }
    #[test]
    fn invalid_or_unlaid_out_views_reject_input() {
        assert!(Picture::fit(0., 720., 1280, 720).is_none());
        assert!(Picture::fit(500., 500., 0, 0).is_none());
        assert!(Picture::fit(500., 500., 800, 600)
            .unwrap()
            .normalize(f32::NAN, 1.)
            .is_none());
    }
}
