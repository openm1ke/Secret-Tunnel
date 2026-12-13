//! Disk space left for unprivileged writers on the actual storage mount.
//! Read at admission and again during writes. Other VPS users, package
//! managers and journals can consume space after an upload was admitted.
use crate::{Capacity, Failure, Limits, Result, Usage};
use std::path::Path;

const GIB: u64 = 1 << 30;
// Separate headroom for record replacement, purge, filesystem block rounding
// and in-flight writes by independent services sharing the same mount.
const METADATA_MARGIN: u64 = 16 << 20;

#[derive(Clone, Copy, Default)]
pub struct Space {
    free: u64,
    reserve: u64,
    low_inodes: bool,
}

impl Space {
    fn new(total: u64, free: u64, low_inodes: bool) -> Self {
        Self {
            free: free.min(total),
            // A percentage alone leaves too little on small VPSes and can
            // prevent even a small upload on a large data volume.
            reserve: total.div_ceil(10).clamp(2 * GIB, 16 * GIB),
            low_inodes,
        }
    }

    pub fn probe(path: &Path) -> std::io::Result<Self> {
        let v = rustix::fs::statvfs(path)?;
        let unit = if v.f_frsize == 0 {
            v.f_bsize
        } else {
            v.f_frsize
        };
        // f_bfree includes blocks that may be reserved for root. Never use
        // them in the capacity reported to the SSH account.
        Ok(Self::new(
            v.f_blocks.saturating_mul(unit),
            v.f_bavail.min(v.f_bfree).saturating_mul(unit),
            v.f_files != 0 && v.f_favail.min(v.f_ffree) < 256,
        ))
    }

    pub fn writable(self) -> u64 {
        if self.low_inodes {
            return 0;
        }
        self.free
            .saturating_sub(self.reserve)
            .saturating_sub(METADATA_MARGIN)
    }

    pub fn check(self, bytes: u64) -> Result<()> {
        if bytes > self.writable() {
            return Err(Failure::QuotaExceeded.into());
        }
        Ok(())
    }

    pub(crate) fn capacity(
        self,
        adaptive: bool,
        limits: Limits,
        usage: Usage,
        pending: u64,
    ) -> Capacity {
        // Only unwritten bytes are still owed. Written bytes already reduced
        // f_bavail and must not be subtracted a second time.
        let room = self.writable().saturating_sub(pending);
        let layout_available_bytes = if adaptive {
            room
        } else {
            room.min(limits.bytes.saturating_sub(usage.reserved_bytes))
        };
        Capacity {
            adaptive,
            fixed_bytes: limits.bytes,
            free_bytes: self.free,
            reserve_bytes: self.reserve,
            pending_bytes: pending,
            available_bytes: if usage.objects >= limits.objects {
                0
            } else {
                layout_available_bytes
            },
            layout_available_bytes,
            objects: usage.objects,
            max_objects: limits.objects,
            low_inodes: self.low_inodes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LIMITS: Limits = Limits {
        bytes: GIB,
        objects: 128,
    };

    #[test]
    fn small_and_large_systems_keep_a_floor_and_exclude_root_only_blocks() {
        assert_eq!(
            Space::new(15 * GIB, 7 * GIB, false).writable(),
            5 * GIB - METADATA_MARGIN
        );
        assert_eq!(
            Space::new(100 * GIB, 30 * GIB, false).writable(),
            20 * GIB - METADATA_MARGIN
        );
        assert_eq!(Space::new(20 * GIB, GIB, false).writable(), 0);
        assert_eq!(
            Space::new(460 * GIB, 45 * GIB, false).writable(),
            29 * GIB - METADATA_MARGIN
        );
        assert_eq!(Space::new(20 * GIB, 16 * GIB, true).writable(), 0);
        assert_eq!(Space::new(0, u64::MAX, false).writable(), 0);
    }

    #[test]
    fn progress_does_not_count_written_blocks_twice() {
        let usage = Usage {
            reserved_bytes: 3 * GIB,
            objects: 1,
        };
        let room = |free, pending| {
            Space::new(16 * GIB, free, false)
                .capacity(true, LIMITS, usage, pending)
                .available_bytes
        };
        assert_eq!(room(8 * GIB, 3 * GIB), room(6 * GIB, GIB));
        assert_eq!(room(6 * GIB, GIB), room(5 * GIB, 0));
        assert_eq!(room(3 * GIB, 2 * GIB), 0);
        assert_eq!(room(6 * GIB, GIB) - room(5 * GIB, GIB), GIB);
        let disk = Space::new(16 * GIB, 8 * GIB, false);
        assert_eq!(disk.capacity(false, LIMITS, usage, 0).available_bytes, 0);
        assert_eq!(
            disk.capacity(
                true,
                LIMITS,
                Usage {
                    objects: 128,
                    ..usage
                },
                0
            )
            .available_bytes,
            0
        );
    }
}
