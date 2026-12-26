//! Tray icon over D-Bus (`StatusNotifierItem`).
//!
//! Port of `Telegram/SourceFiles/platform/linux/tray_linux.cpp`.

use std::sync::Arc;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, StandardItem};

use crate::error::{PlatformError, Result};
use crate::tray::{
    RgbaImage, TrayConfig, TrayEvent, TrayMenuItem, app_icon, compose_icon_with_counter,
    format_tray_tooltip,
};

/// Sizes the panels ask for; each picks the nearest one.
const ICON_SIZES: [u32; 3] = [22, 32, 48];

struct Item {
    config: TrayConfig,
    on_event: Arc<dyn Fn(TrayEvent) + Send + Sync>,
}

pub(crate) struct LinuxTray {
    handle: Handle<Item>,
}

impl LinuxTray {
    pub(crate) fn new(
        config: TrayConfig,
        on_event: Arc<dyn Fn(TrayEvent) + Send + Sync>,
    ) -> Result<Self> {
        Item { config, on_event }
            .spawn()
            .map(|handle| Self { handle })
            .map_err(|err| PlatformError::Ipc(format!("no tray in this desktop: {err}")))
    }

    pub(crate) fn update(&self, change: impl FnOnce(&mut TrayConfig)) {
        self.handle.update(|item| change(&mut item.config));
    }
}

impl Drop for LinuxTray {
    fn drop(&mut self) {
        self.handle.shutdown().wait();
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        super::desktop::DESKTOP_ID.to_owned()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::Communications
    }

    fn title(&self) -> String {
        self.config.app_name.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let config = &self.config;
        ICON_SIZES
            .iter()
            .map(|&size| {
                // Panels are dark in most desktops, and there is no common way to ask.
                let base = match &config.base_icon {
                    Some(icon) => icon.clone(),
                    None => app_icon(size, config.monochrome, true),
                };
                argb_icon(&compose_icon_with_counter(
                    &base,
                    config.unread_count,
                    config.muted,
                    size < 32,
                    config.monochrome,
                    Some(true),
                    config.colors,
                ))
            })
            .collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let config = &self.config;
        ksni::ToolTip {
            title: config
                .tooltip
                .clone()
                .unwrap_or_else(|| format_tray_tooltip(&config.app_name, config.unread_count)),
            ..ksni::ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.on_event)(TrayEvent::LeftClick);
    }

    fn menu_about_to_show(&mut self) {
        (self.on_event)(TrayEvent::ContextMenuOpening);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        self.config
            .menu
            .iter()
            .map(|item| match item {
                TrayMenuItem::Separator => ksni::MenuItem::Separator,
                TrayMenuItem::Action {
                    id,
                    label,
                    enabled,
                    checked,
                } => {
                    let id = *id;
                    let activate = Box::new(move |item: &mut Self| {
                        (item.on_event)(TrayEvent::MenuItem(id));
                    });
                    // An underscore marks a keyboard shortcut in these menus; two show one.
                    let label = label.replace('_', "__");
                    if *checked {
                        CheckmarkItem {
                            label,
                            enabled: *enabled,
                            checked: true,
                            activate,
                            ..CheckmarkItem::default()
                        }
                        .into()
                    } else {
                        StandardItem {
                            label,
                            enabled: *enabled,
                            activate,
                            ..StandardItem::default()
                        }
                        .into()
                    }
                }
            })
            .collect()
    }
}

/// `StatusNotifierItem` wants ARGB with the alpha byte first.
fn argb_icon(image: &RgbaImage) -> ksni::Icon {
    let mut data = image.pixels.clone();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: i32::try_from(image.width).unwrap_or(0),
        height: i32::try_from(image.height).unwrap_or(0),
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_become_argb() {
        let image = RgbaImage::from_rgba(1, 2, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        let icon = argb_icon(&image);
        assert_eq!((icon.width, icon.height), (1, 2));
        assert_eq!(icon.data, [4, 1, 2, 3, 8, 5, 6, 7]);
    }
}
