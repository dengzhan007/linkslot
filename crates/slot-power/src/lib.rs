macro_rules! eprintln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

pub mod axp;
pub mod cpufreq;
mod device;
mod motor;
mod power;
mod sim;

pub use axp::configure_short_press_power_on;
pub use device::{
    apply_backlight_step, card_kernel_lines, card_mount_in, has_bit, motor_change, read_only,
    read_only_in, record_first_frame, rumble_node, stage_repair, take_repair_result,
    trace_first_frame, uptime_seconds, CardMount, DevicePlatform,
};
pub use motor::Motor;
pub use power::Power;
pub use sim::SimPlatform;

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use slot_model::{Battery, Charge, CpuPerformanceMode};

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum RepairResult {
    Repaired,
    Clean,
    Failed,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum LedState {
    Off,
    Running,
    Low,
    Charging,
    Charged,
}

pub trait Platform: Send {
    fn set_backlight(&mut self, step: u8);
    fn battery(&self) -> Option<Battery>;
    fn charge(&self) -> Charge;
    fn set_led(&mut self, state: LedState);
    fn poweroff(&mut self) -> !;
    fn restart(&mut self) -> !;
    fn root(&self) -> &Path;
    fn now(&self) -> i64;
    fn set_clock(&mut self, secs: i64);
    fn set_rumble(&mut self, strength: u16);

    /// H700 CPU 性能档位；非设备平台默认空实现。
    fn set_cpu_performance(&mut self, _mode: CpuPerformanceMode) {}

    /// 书架稳态 CPU 性能档位；BaseOS 等价于 `Eco`，PaperPlane 封顶 720 MHz。
    fn set_cpu_shelf(&mut self) {
        self.set_cpu_performance(CpuPerformanceMode::Eco);
    }

    /// 纯 CPU 加速档位；BaseOS 等价于 `Max`，PaperPlane 仅拉满 CPU（GPU 维持 420 MHz）。
    fn set_cpu_boost(&mut self) {
        self.set_cpu_performance(CpuPerformanceMode::Max);
    }

    fn relink_adb(&mut self) -> bool {
        false
    }

    fn headphones(&self) -> bool {
        false
    }

    fn card_read_only(&self) -> bool {
        false
    }

    fn card_log(&self) -> Option<PathBuf> {
        None
    }

    fn card_kernel_lines(&self) -> Vec<String> {
        Vec::new()
    }

    fn repair_card(&mut self) -> ! {
        self.restart()
    }

    fn take_repair_result(&mut self) -> Option<RepairResult> {
        None
    }
}

pub trait LidPolicy {
    fn on_close(&mut self);
    fn on_open(&mut self);
    fn timeout(&self) -> Duration;
}
