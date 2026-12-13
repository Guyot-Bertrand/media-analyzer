//! Pic de mémoire résidente du processus (`VmHWM`), pour les tests de mémoire bornée.

/// `VmHWM` du processus (pic de mémoire résidente), en octets.
///
/// # Panics
/// Si `/proc/self/status` est illisible ou sans `VmHWM` (hors de Linux).
#[must_use]
pub fn vm_hwm() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb: u64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap();
    kb * 1024
}

/// Ramène `VmHWM` au niveau courant (`/proc/self/clear_refs`) : seul ce qui suit le relève.
///
/// # Panics
/// Si `/proc/self/clear_refs` n'est pas inscriptible.
pub fn reset_vm_hwm() {
    std::fs::write("/proc/self/clear_refs", "5")
        .expect("remise à zéro de VmHWM impossible (/proc/self/clear_refs)");
}
