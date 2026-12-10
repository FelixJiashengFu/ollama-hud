use std::collections::HashMap;

use crate::models::EnergyPoint;

#[derive(Debug, Clone, Default)]
struct GpuEnergyAcc {
    joules: f64,
    last_sample: Option<(i64, Option<f64>)>,
}

/// Integrates GPU board power via trapezoidal rule and tracks monotonic CPU RAPL energy.
#[derive(Debug, Clone, Default)]
pub struct EnergyTracker {
    gpu: HashMap<usize, GpuEnergyAcc>,
    cpu_j: Option<f64>,
    cpu_watts: f64,
    cpu_t_ms: i64,
}

impl EnergyTracker {
    pub fn add_gpu_power(&mut self, idx: usize, watts: Option<f64>, t_ms: i64) {
        let acc = self.gpu.entry(idx).or_default();
        let watts = watts.filter(|w| w.is_finite() && *w >= 0.0);
        if let Some((last_t_ms, last_watts)) = acc.last_sample {
            let elapsed_ms = t_ms.saturating_sub(last_t_ms);
            if elapsed_ms < 0 {
                return;
            }
            // Treat a suspend, device loss or unsupported power field as a gap.
            if elapsed_ms <= 10_000
                && let (Some(last_watts), Some(watts)) = (last_watts, watts)
            {
                acc.joules += (last_watts * 0.5 + watts * 0.5) * elapsed_ms as f64 / 1000.0;
            }
        }
        acc.last_sample = Some((t_ms, watts));
    }

    pub fn invalidate_gpu_power(&mut self, t_ms: i64) {
        for acc in self.gpu.values_mut() {
            if acc.last_sample.is_none_or(|(last, _)| t_ms >= last) {
                acc.last_sample = Some((t_ms, None));
            }
        }
    }

    pub fn update_cpu_energy(&mut self, energy_j: Option<f64>, watts: Option<f64>, t_ms: i64) {
        if t_ms < self.cpu_t_ms {
            return;
        }
        let energy_j = energy_j.filter(|ej| ej.is_finite() && *ej >= 0.0);
        if let Some(ej) = energy_j {
            self.cpu_j = Some(self.cpu_j.map_or(ej, |base| base.max(ej)));
        }
        self.cpu_watts = energy_j
            .and(watts)
            .filter(|w| w.is_finite() && *w >= 0.0)
            .unwrap_or(0.0);
        self.cpu_t_ms = t_ms;
    }

    pub fn snapshot_at(&self, now_ms: i64) -> EnergyPoint {
        let mut gpu_j = 0.0;
        for acc in self.gpu.values() {
            gpu_j += acc.joules;
            if let Some((last, Some(watts))) = acc.last_sample {
                gpu_j += watts * extrapolation_seconds(now_ms, last);
            }
        }
        let cpu_j = self
            .cpu_j
            .map(|base| base + self.cpu_watts * extrapolation_seconds(now_ms, self.cpu_t_ms));
        EnergyPoint {
            t: now_ms,
            gpu_j,
            cpu_j,
        }
    }
}

fn extrapolation_seconds(now_ms: i64, last_ms: i64) -> f64 {
    now_ms.saturating_sub(last_ms).clamp(0, 2000) as f64 / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trapezoidal_gpu_integration_and_extrapolation() {
        let mut tr = EnergyTracker::default();
        tr.add_gpu_power(0, Some(100.0), 1000);
        tr.add_gpu_power(0, Some(200.0), 2000); // avg 150W * 1s = 150 J
        tr.add_gpu_power(0, Some(200.0), 3000); // avg 200W * 1s = 200 J -> 350 J

        let pt = tr.snapshot_at(3500); // +0.5s * 200W = 450 J
        assert!((pt.gpu_j - 450.0).abs() < 1e-6);
        assert!(pt.cpu_j.is_none());

        // Extrapolation capped at 2 seconds
        let capped = tr.snapshot_at(10_000);
        assert!((capped.gpu_j - 750.0).abs() < 1e-6);
    }

    #[test]
    fn tracks_cpu_rapl_energy() {
        let mut tr = EnergyTracker::default();
        tr.update_cpu_energy(Some(1000.0), Some(50.0), 5000);
        let pt = tr.snapshot_at(6000);
        assert!((pt.cpu_j.unwrap() - 1050.0).abs() < 1e-6);
    }

    #[test]
    fn skips_unobserved_gpu_intervals_and_ignores_out_of_order_samples() {
        let mut tr = EnergyTracker::default();
        tr.add_gpu_power(0, Some(100.0), 1000);
        tr.add_gpu_power(0, Some(100.0), 2000);
        tr.add_gpu_power(0, Some(1000.0), 1500);
        tr.invalidate_gpu_power(3000);
        tr.add_gpu_power(0, Some(500.0), 4000);
        tr.add_gpu_power(0, Some(500.0), 60_000);
        assert_eq!(tr.snapshot_at(60_000).gpu_j, 100.0);
    }
}
