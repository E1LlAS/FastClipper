//! Apply a reversible CPU budget to this worker's own offline child process.
//! The owned Child handle can't be confused with a reused process id.
use std::{os::windows::io::AsRawHandle, process::Child};
use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetPriorityClass, GetProcessAffinityMask, NORMAL_PRIORITY_CLASS,
    SetPriorityClass, SetProcessAffinityMask,
};

#[derive(Default)]
pub(crate) struct Background {
    quiet: bool,
    lowered: bool,
    affinity: Option<(usize, usize)>,
}

fn reduced_mask(allowed: usize) -> usize {
    // Limit only the CPUs the child was already allowed to use.
    let mut remaining = allowed;
    let mut selected = 0;
    for _ in 0..(allowed.count_ones() / 2).clamp(1, 2) {
        selected |= remaining & remaining.wrapping_neg();
        remaining &= remaining.wrapping_sub(1);
    }
    selected
}

impl Background {
    pub(crate) fn update(&mut self, child: &Child, quiet: bool) {
        if self.quiet == quiet {
            return;
        }
        self.quiet = quiet;
        let h = child.as_raw_handle();
        let (mut current, mut system) = (0, 0);
        // SAFETY: the handle is borrowed from a live Child; all out pointers are
        // valid for the duration of these calls. Scheduling is best effort.
        unsafe {
            let priority = GetPriorityClass(h);
            let known = GetProcessAffinityMask(h, &mut current, &mut system) != 0 && current != 0;
            if quiet {
                self.lowered = priority == NORMAL_PRIORITY_CLASS
                    && SetPriorityClass(h, BELOW_NORMAL_PRIORITY_CLASS) != 0;
                let selected = reduced_mask(current);
                if known && current != selected && SetProcessAffinityMask(h, selected) != 0 {
                    self.affinity = Some((current, selected));
                }
            } else {
                // Leave manual changes made while hidden alone.
                if self.lowered
                    && priority == BELOW_NORMAL_PRIORITY_CLASS
                    && !crate::performance::background()
                {
                    SetPriorityClass(h, NORMAL_PRIORITY_CLASS);
                }
                self.lowered = false;
                if let Some((original, ours)) = self.affinity.take()
                    && known
                    && current == ours
                    && original & system == original
                {
                    SetProcessAffinityMask(h, original);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_cpu_mask_is_nonempty_and_respects_existing_affinity() {
        for mask in [
            1,
            2,
            0b1010,
            0xf0f0,
            usize::MAX,
            1usize << (usize::BITS - 1),
        ] {
            let reduced = reduced_mask(mask);
            assert_ne!(reduced, 0);
            assert_eq!(reduced & mask, reduced);
            assert!(reduced.count_ones() <= 2);
            if mask.count_ones() > 1 {
                assert_ne!(reduced, mask);
            }
        }
        assert_eq!(reduced_mask(0), 0);
    }
}
