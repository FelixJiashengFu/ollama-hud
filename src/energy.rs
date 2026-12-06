use std::collections::HashMap;

use crate::models::EnergyPoint;

#[derive(Debug, Clone, Default)]
struct GpuEnergyAcc {
    joules: f64,
    last_watts: f64,
    last_t_ms: i64,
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
        let Some(acc) = self.gpu.get_mut(&idx) else {
            self.gpu.insert(
                idx,
                GpuEnergyAcc {
                    joules: 0.0,
                    last_watts: watts.unwrap_or(0.0).max(0.0),
                    last_t_ms: t_ms,
                },
            );
            return;
        };

        if let Some(w) = watts
            && w.is_finite()
            && w >= 0.0
        {
            let dt_sec = ((t_ms - acc.last_t_ms).max(0) as f64) / 1000.0;
            // Guard against huge sleep/suspend gaps distorting energy totals.
            let clamped_dt = dt_sec.min(10.0);
            acc.joules += ((acc.last_watts + w) * 0.5) * clamped_dt;
            acc.last_watts = w;
        }
        if t_ms >= acc.last_t_ms {
            acc.last_t_ms = t_ms;
        }
    }

    pub fn update_cpu_energy(&mut self, energy_j: Option<f64>, watts: Option<f64>, t_ms: i64) {
        if let Some(ej) = energy_j
            && ej.is_finite()
            && ej >= 0.0
        {
            self.cpu_j = Some(ej);
            self.cpu_watts = watts.unwrap_or(0.0).max(0.0);
            self.cpu_t_ms = t_ms;
        }
    }

    pub fn snapshot_at(&self, now_ms: i64) -> EnergyPoint {
        let mut gpu_j = 0.0;
        for acc in self.gpu.values() {
            let dt = (((now_ms - acc.last_t_ms).max(0) as f64) / 1000.0).min(2.0);
            gpu_j += acc.joules + acc.last_watts * dt;
        }
        let cpu_j = self.cpu_j.map(|base| {
            let dt = (((now_ms - self.cpu_t_ms).max(0) as f64) / 1000.0).min(2.0);
            base + self.cpu_watts * dt
        });
        EnergyPoint {
            t: now_ms,
            gpu_j,
            cpu_j,
        }
    }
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
}
