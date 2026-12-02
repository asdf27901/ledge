use serde::Serialize;
use std::time::Instant;

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SysStats {
    pub cpu_pct: f32,
    pub ram_pct: u8,
    pub down_bps: u64,
    pub up_bps: u64,
}

/// Lightweight native Win32 sampler for CPU %, RAM %, and live network RX/TX bytes/sec.
pub struct SysMonitor {
    prev_idle: u64,
    prev_total: u64,
    prev_rx: u64,
    prev_tx: u64,
    prev_net_ts: Option<Instant>,
}

impl SysMonitor {
    pub fn new() -> Self {
        let mut s = Self {
            prev_idle: 0,
            prev_total: 0,
            prev_rx: 0,
            prev_tx: 0,
            prev_net_ts: None,
        };
        let _ = s.sample_cpu();
        let _ = s.sample_net();
        s
    }

    pub fn sample(&mut self, need_cpu: bool, need_ram: bool, need_net: bool) -> SysStats {
        let cpu_pct = if need_cpu { self.sample_cpu() } else { 0.0 };
        let ram_pct = if need_ram { sample_ram_pct() } else { 0 };
        let (down_bps, up_bps) = if need_net {
            self.sample_net()
        } else {
            (0, 0)
        };
        SysStats {
            cpu_pct,
            ram_pct,
            down_bps,
            up_bps,
        }
    }

    pub fn sample_cpu(&mut self) -> f32 {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::FILETIME;
            use windows::Win32::System::Threading::GetSystemTimes;

            let ft_to_u64 =
                |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
            let mut idle = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
                return 0.0;
            }
            let idle_v = ft_to_u64(idle);
            let total_v = ft_to_u64(kernel).saturating_add(ft_to_u64(user));
            let d_idle = idle_v.saturating_sub(self.prev_idle);
            let d_total = total_v.saturating_sub(self.prev_total);
            self.prev_idle = idle_v;
            self.prev_total = total_v;
            if d_total == 0 {
                return 0.0;
            }
            let busy = d_total.saturating_sub(d_idle) as f64;
            ((busy / d_total as f64) * 100.0).clamp(0.0, 100.0) as f32
        }
        #[cfg(not(windows))]
        {
            0.0
        }
    }

    fn sample_net(&mut self) -> (u64, u64) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::NetworkManagement::IpHelper::{
                FreeMibTable, GetIfTable2, MIB_IF_TABLE2,
            };
            use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

            let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table_ptr).is_err() || table_ptr.is_null() {
                return (0, 0);
            }
            let count = (*table_ptr).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count);
            let mut rx_total = 0u64;
            let mut tx_total = 0u64;
            for row in rows {
                if !should_count_interface(
                    row.Type,
                    row.OperStatus == IfOperStatusUp,
                    row.InterfaceAndOperStatusFlags._bitfield,
                ) {
                    continue;
                }
                rx_total = rx_total.saturating_add(row.InOctets);
                tx_total = tx_total.saturating_add(row.OutOctets);
            }
            FreeMibTable(table_ptr as *const _);

            let now = Instant::now();
            let res = if let Some(prev_ts) = self.prev_net_ts {
                let dt = now.duration_since(prev_ts).as_secs_f64();
                if dt > 0.1 {
                    let drx = rx_total.saturating_sub(self.prev_rx);
                    let dtx = tx_total.saturating_sub(self.prev_tx);
                    ((drx as f64 / dt) as u64, (dtx as f64 / dt) as u64)
                } else {
                    (0, 0)
                }
            } else {
                (0, 0)
            };
            self.prev_rx = rx_total;
            self.prev_tx = tx_total;
            self.prev_net_ts = Some(now);
            res
        }
        #[cfg(not(windows))]
        {
            (0, 0)
        }
    }
}

/// Determines whether a `MIB_IF_ROW2` entry represents a real active physical NIC or VPN tunnel.
///
/// `MIB_IF_ROW2.InterfaceAndOperStatusFlags` bit layout (Windows SDK `netioapi.h`):
/// - bit 0 (`0x01`): `HardwareInterface`
/// - bit 1 (`0x02`): `FilterInterface` (WFP / Npcap / QoS lightweight filter shims — must skip to avoid double counting)
/// - bit 2 (`0x04`): `ConnectorPresent` (physical cable / radio present — MUST keep!)
/// - bit 4 (`0x10`): `NotMediaConnected`
#[cfg_attr(not(windows), allow(dead_code))]
fn should_count_interface(if_type: u32, oper_up: bool, flags: u8) -> bool {
    if if_type == 24 || !oper_up {
        return false;
    }
    if (flags & 0x02) != 0 || (flags & 0x10) != 0 {
        return false;
    }
    let is_hw = (flags & 0x01) != 0;
    is_hw || if_type == 53 || if_type == 131
}

fn sample_ram_pct() -> u8 {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut ms).is_ok() {
            ms.dwMemoryLoad.min(100) as u8
        } else {
            0
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_filter_keeps_physical_nic_and_skips_ndis_filters() {
        // Realtek GbE Ethernet: type=6, up, HardwareInterface (0x01) | ConnectorPresent (0x04) = 0x05
        assert!(should_count_interface(6, true, 0x05));
        // NDIS WFP/Npcap/QoS filter shim: type=6, up, FilterInterface (0x02)
        assert!(!should_count_interface(6, true, 0x02));
        assert!(!should_count_interface(6, true, 0x03));
        // Loopback (type=24) & disconnected media (0x10)
        assert!(!should_count_interface(24, true, 0x01));
        assert!(!should_count_interface(6, true, 0x15));
        assert!(!should_count_interface(6, false, 0x05));
        // Virtual Hyper-V / WSL switch bridge without HardwareInterface flag
        assert!(!should_count_interface(6, true, 0x00));
        // Active VPN / tunnel adapter (type=53 or 131, non-filter)
        assert!(should_count_interface(53, true, 0x00));
        assert!(should_count_interface(131, true, 0x00));
    }
}
