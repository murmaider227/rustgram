//! A program of its own: any other test that holds COM would hide the fault.

use tg_audio::{DeviceManager, DeviceType};

/// The second thread asked an enumerator of an unloaded library: the whole program ended with an access violation.
#[test]
fn devices_are_listed_after_the_thread_that_asked_first_has_ended() {
    for _ in 0..3 {
        std::thread::spawn(|| {
            let manager = DeviceManager::new();
            let _ = manager.devices(DeviceType::Playback);
            let _ = manager.devices(DeviceType::Capture);
        })
        .join()
        .expect("the devices");
    }
}
