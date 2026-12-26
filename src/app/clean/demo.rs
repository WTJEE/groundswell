//! Made-up drives and folders, for pictures.

use super::*;
use crate::sys::space::Tree;
use crate::sys::sweep::{Count, Kind, State, groups};

const GB: u64 = 1 << 30;
const MB: u64 = 1 << 20;

pub fn fill(c: &mut Clean) {
    let drive = |root: &str, name: &str, total, free| Drive { root: root.into(), name: name.into(), total: total * GB, free: free * GB };
    c.drives = vec![drive("C:\\", "Windows", 476, 31), drive("D:\\", "Pictures", 931, 402)];

    // Which of them is there does not matter: every size below is made up.
    c.sweep.groups = groups();
    let size = |id: &str, part: usize| match (id, part) {
        ("temp", 0) => (3412 * MB, 18_204),
        ("reports", 0) => (612 * MB, 9),
        ("reports", 1) => (24 * MB, 41),
        ("thumbs", 0) => (186 * MB, 22),
        ("browsers", 1) => (1320 * MB, 9_811),
        ("shaders", 0) => (244 * MB, 63),
        ("shaders", 1) => (1890 * MB, 205),
        ("tools", 0) => (2210 * MB, 41_377),
        ("tools", 2) => (870 * MB, 1_204),
        ("bin", 0) => (5120 * MB, 318),
        ("updates", 0) => (1430 * MB, 77),
        _ => (0, 0),
    };
    let one = |g: &crate::sys::sweep::Group| {
        (0..g.parts.len())
            .map(|p| {
                let (s, n) = size(g.id, p);
                Count::of(s, n, if g.id == "windows-temp" { State::Denied } else { State::Ready })
            })
            .collect()
    };
    c.sweep.counts = Arc::new(c.sweep.groups.iter().map(one).collect());
    c.sweep.ticks = c.sweep.groups.iter().map(|g| g.ticked && g.kind == Kind::Files).collect();

    let folders = [
        ("Users", 268 * GB, 412_880),
        ("Program Files", 74 * GB, 96_120),
        ("Windows", 38 * GB, 214_302),
        ("Games", 41 * GB, 31_077),
        ("Program Files (x86)", 11 * GB, 40_212),
        ("ProgramData", 9 * GB, 12_876),
        ("Recovery", 740 * MB, 12),
        (r"Users\Public", 268 * GB, 412_880),
        (r"Users\Public\Videos", 142 * GB, 604),
        (r"Users\Public\Pictures", 58 * GB, 31_442),
        (r"Users\Public\Projects", 36 * GB, 371_005),
        (r"Users\Public\Music", 19 * GB, 4_120),
        (r"Users\Public\Documents", 8 * GB, 3_322),
        (r"Users\Public\Downloads", 5 * GB, 387),
        (r"Users\Public\Videos\Harbour in winter", 88 * GB, 212),
        (r"Users\Public\Videos\Mountains", 54 * GB, 392),
    ];
    let big = [
        (r"Users\Public\Videos\Harbour in winter", "Morning, first light.mov", 21 * GB),
        (r"Users\Public\Videos\Mountains", "The long way up.mov", 17 * GB),
        ("Games", "world.pak", 14 * GB),
        (r"Users\Public\Projects", "Backup of the old computer.zip", 9 * GB),
        (r"Users\Public\Downloads", "Installer.iso", 4 * GB),
        ("Windows", "MEMORY.DMP", 2 * GB),
        (r"Users\Public\Pictures", "Panorama.tif", 940 * MB),
    ];
    c.space.root = Some("C:\\".into());
    c.space.tree = Some(Tree::made_up("C:\\", &folders, &big));
}
