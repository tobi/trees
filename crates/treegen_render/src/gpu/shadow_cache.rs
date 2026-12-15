//! Keep sampling one complete light-space map while filling the next.
//! Each slice contributes disjoint placements to a depth-only minimum
//! (reversed Z maximum), so the result is independent of slice order.
use super::Vec3;

#[derive(Default)]
pub(super) struct ShadowCache {
    current: Option<(Vec3, Vec3)>,
    second: bool,
    next: Option<(Vec3, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Refresh {
    All,
    Reuse,
    Slice(u8),
}

pub(super) struct Selection {
    pub center: Vec3,
    pub second: bool,
    pub refresh: Refresh,
    /// Translation applied to casters only. The camera samples the current map.
    pub shift: Vec3,
}

impl ShadowCache {
    pub(super) fn select(&mut self, center: Vec3, sun: Vec3, cacheable: bool) -> Selection {
        if cacheable
            && let Some((origin, dir)) = self.current
            && dir == sun
        {
            let step = center - origin;
            let d2 = step.length_squared();
            if d2 <= 64. {
                // At 144 km/h there are 7.5 frames between 3 and 8 m at
                // 60 FPS. Skip speculative work after a large camera step.
                if self.next.is_none() && (9.0..=22.5625).contains(&d2) {
                    self.next = Some((origin + step.normalize() * 8., 0));
                }
                if let Some((target, slice)) = &mut self.next
                    && *slice < 4
                {
                    let refresh = Refresh::Slice(*slice);
                    *slice += 1;
                    return Selection {
                        center: origin,
                        second: self.second,
                        refresh,
                        shift: origin - *target,
                    };
                }
                return Selection {
                    center: origin,
                    second: self.second,
                    refresh: Refresh::Reuse,
                    shift: Vec3::ZERO,
                };
            }
            // Never expose a partially drawn map. Camera cuts and changes
            // of direction refresh immediately at the requested position.
            if let Some((target, 4)) = self.next
                && target.distance_squared(center) < 9.
            {
                self.second = !self.second;
                self.current = Some((target, sun));
                self.next = None;
                return Selection {
                    center: target,
                    second: self.second,
                    refresh: Refresh::Reuse,
                    shift: Vec3::ZERO,
                };
            }
        }
        self.current = cacheable.then_some((center, sun));
        self.second = false;
        self.next = None;
        Selection {
            center,
            second: false,
            refresh: Refresh::All,
            shift: Vec3::ZERO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(cache: &mut ShadowCache, x: f32) -> Selection {
        cache.select(Vec3::X * x, Vec3::Y, true)
    }
    #[test]
    fn each_slice_targets_one_map_and_the_camera_sees_only_complete_maps() {
        let mut map = ShadowCache::default();
        assert_eq!(at(&mut map, 0.).refresh, Refresh::All);
        for lap in 0..3 {
            let base = 8. * lap as f32;
            assert_eq!(at(&mut map, base + 2.).refresh, Refresh::Reuse);
            for s in 0..4 {
                let p = at(&mut map, base + 3. + s as f32);
                assert_eq!(p.refresh, Refresh::Slice(s));
                assert_eq!(p.second, lap % 2 != 0);
                assert_eq!(p.center, Vec3::X * base);
                assert_eq!(p.shift, -8. * Vec3::X);
            }
            assert_eq!(at(&mut map, base + 8.).center, Vec3::X * base);
            let p = at(&mut map, base + 9.);
            assert_eq!(p.refresh, Refresh::Reuse);
            assert_eq!(p.second, lap % 2 == 0);
            assert_eq!(p.center, Vec3::X * (base + 8.));
        }
    }
    #[test]
    fn incomplete_or_stale_maps_fall_back_to_a_full_refresh() {
        let mut map = ShadowCache::default();
        at(&mut map, 0.);
        at(&mut map, 4.);
        assert_eq!(at(&mut map, 9.).refresh, Refresh::All);
        for _ in 0..4 {
            at(&mut map, 13.);
        }
        assert_eq!(at(&mut map, -1.).refresh, Refresh::All);
        assert_eq!(map.select(Vec3::ZERO, Vec3::Z, true).refresh, Refresh::All);
        assert_eq!(map.select(Vec3::ZERO, Vec3::Z, false).refresh, Refresh::All);
        assert_eq!(map.select(Vec3::ZERO, Vec3::Z, true).refresh, Refresh::All);
    }
}
