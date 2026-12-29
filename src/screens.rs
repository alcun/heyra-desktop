//! The screens there are, named by where they are from the main one ("Left"), so a choice
//! still means the same screen after a restart. Linux goes by each screen's own name.

use std::sync::Mutex;

/// The screen the orb is on, by name. None, or one that isn't plugged in: the main one.
pub static ORB_SCREEN: Mutex<Option<String>> = Mutex::new(None);

pub fn chosen() -> Option<String> {
    ORB_SCREEN.lock().unwrap().clone()
}

/// A screen's left, top, width and height; tops count down.
#[cfg(not(target_os = "linux"))]
pub type Area = (f64, f64, f64, f64);

/// Names for screens, the main one first.
#[cfg(not(target_os = "linux"))]
pub fn names(areas: &[Area]) -> Vec<String> {
    let Some(&main) = areas.first() else { return Vec::new() };
    let middle = |a: Area| (a.0 + a.2 / 2., a.1 + a.3 / 2.);
    let mut names = vec!["Main".to_string()];
    for &area in &areas[1..] {
        let (dx, dy) = (middle(area).0 - middle(main).0, middle(area).1 - middle(main).1);
        // By the side it's most to, whatever the screens' shapes.
        let side = match (dx.abs() / (area.2 + main.2) >= dy.abs() / (area.3 + main.3), dx < 0., dy < 0.) {
            (true, true, _) => "Left",
            (true, false, _) => "Right",
            (false, _, true) => "Above",
            (false, _, false) => "Below",
        };
        let same = names.iter().filter(|n| n.starts_with(side)).count();
        names.push(if same == 0 { side.into() } else { format!("{side} {}", same + 1) });
    }
    names
}

/// Which of `areas` the orb goes on.
#[cfg(not(target_os = "linux"))]
pub fn pick(areas: &[Area]) -> usize {
    chosen().and_then(|c| names(areas).iter().position(|n| *n == c)).unwrap_or(0)
}

#[cfg(all(test, not(target_os = "linux")))]
mod tests {
    use super::names;

    #[test]
    fn screens_are_named_by_where_they_are() {
        let main = (0., 0., 2560., 1440.);
        assert_eq!(names(&[main]), ["Main"]);
        assert_eq!(names(&[main, (-2560., -262., 2560., 1600.)]), ["Main", "Left"]);
        assert_eq!(names(&[main, (2560., 300., 1080., 1920.), (300., -1080., 1920., 1080.)]), ["Main", "Right", "Above"]);
        assert_eq!(names(&[main, (-1920., 0., 1920., 1080.), (-3840., 0., 1920., 1080.), (0., 1440., 1920., 1080.)]), ["Main", "Left", "Left 2", "Below"]);
        assert!(names(&[]).is_empty());
    }
}
