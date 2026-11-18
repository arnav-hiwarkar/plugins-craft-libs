use craft_behavior::placement::{Defaults, Placement};
use craft_behavior::{Monitor, MonitorKey};

use crate::plugin::{Around, By, NotOwned, Owner, PluginWindow, PluginWindows, Stack, Surface};
use crate::policy::{
    Backend, CaptionFamily, Captions, Desktop, DesktopKind, Frame, MacInset, Os, Runtime, TitleBarPref, WindowKind, decide, tool_frame,
};
use crate::{Button, Document, Layout, WindowList, WindowMenu};

fn owner() -> Owner {
    Owner::new("com.example.color", "Color Tools")
}

fn window(key: &str, title: &str, surface: Surface) -> PluginWindow {
    PluginWindow::new(owner(), key, title, surface)
}

#[test]
fn plugin_window_in_menu_with_owner_label() {
    let mut docs: WindowList<&str> = WindowList::new();
    docs.open("Book1");
    let mut plugins = PluginWindows::new();
    let p = plugins.open(window("mixer", "Mixer", Surface::Palette));
    let menu = |plugins: &PluginWindows| {
        WindowMenu::new(&docs, |_, name| Document { key: *name, name: name.to_string(), dirty: false }).with_plugins(plugins)
    };
    let entries = |plugins: &PluginWindows| menu(plugins).entries().iter().map(|e| (e.title.clone(), e.owner.clone())).collect::<Vec<_>>();
    assert_eq!(entries(&plugins), vec![("Book1".to_string(), None), ("Mixer — Color Tools".to_string(), Some("Color Tools".to_string()))]);
    assert_eq!(menu(&plugins).title(p), Some("Mixer — Color Tools"));
    assert_eq!(menu(&plugins).get(p).map(|e| (e.active, e.dirty)), Some((false, false)));
    assert_eq!(plugins.get(p).map(PluginWindow::placement_key), Some("plugin/com.example.color/mixer".to_string()));

    assert_eq!(plugins.set_title(p, By::Plugin("com.example.color"), "Save\u{202E}\nNow"), Ok(()));
    assert_eq!(plugins.get(p).map(PluginWindow::label), Some("Save Now — Color Tools".to_string()));
    assert_eq!(plugins.set_title(p, By::Plugin("com.other"), "x"), Err(NotOwned));
    assert!(plugins.close(p, By::Plugin("com.other")).is_err());
    assert!(plugins.owns(p, "com.example.color"));
    assert!(!plugins.owns(p, "com.other"));
    assert_eq!(window("bare", "", Surface::Floating).label(), "Color Tools");
    assert_eq!(Owner::new("x", &"n".repeat(500)).name.len(), 120);

    assert_eq!(plugins.open(window("mixer", "Again", Surface::Palette)), p);
    let other = plugins.open(PluginWindow::new(Owner::new("com.other", "Other"), "mixer", "Mixer", Surface::Floating));
    assert_ne!(other, p);
    assert_eq!(plugins.close_plugin("com.example.color"), vec![p]);
    assert_eq!(plugins.set_title(p, By::Host, "gone"), Err(NotOwned));
    assert_eq!(plugins.close(other, By::Host).map(|w| w.key().to_string()), Ok("mixer".to_string()));
    assert_eq!(entries(&plugins), vec![("Book1".to_string(), None)]);
}

#[test]
fn plugin_window_uses_app_frame_policy() {
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let app = |os: Os, pref: TitleBarPref| decide(os, Runtime::Native, Backend::X11, &desktop, WindowKind::Main, pref, None).frame;
    let windows = app(Os::Windows, TitleBarPref::Integrated);
    let plan = |surface: Surface, frame: &Frame, os: Os| window("w", "W", surface).plan(frame, os, Runtime::Native);

    for surface in [Surface::Floating, Surface::Topmost, Surface::Fullscreen] {
        let p = plan(surface, &windows, Os::Windows);
        assert_eq!((p.frame, p.kind, p.title.as_str()), (windows.clone(), WindowKind::Dialog, "W — Color Tools"), "{surface:?}");
    }
    let palette = plan(Surface::Palette, &windows, Os::Windows);
    assert_eq!(palette.frame, tool_frame(Os::Windows, Runtime::Native));
    assert_eq!((palette.kind, palette.taskbar, palette.stack, palette.saves_placement), (WindowKind::Tool, false, Stack::Palette, true));

    let modal = plan(Surface::Modal, &windows, Os::Windows);
    assert_eq!(
        modal.frame,
        Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: Layout { left: vec![], right: vec![Button::Close] } })
    );
    assert_eq!((modal.blocks_app, modal.stack, modal.saves_placement, modal.taskbar), (true, Stack::Modal, false, false));

    assert_eq!(plan(Surface::Floating, &app(Os::Windows, TitleBarPref::System), Os::Windows).frame, Frame::Native);
    assert_eq!(plan(Surface::Floating, &app(Os::Mac, TitleBarPref::Integrated), Os::Mac).frame, Frame::Inset(MacInset::default()));
    assert_eq!(plan(Surface::Topmost, &windows, Os::Windows).stack, Stack::Topmost);
    assert!(!plan(Surface::Fullscreen, &windows, Os::Windows).saves_placement);

    let overlay = plan(Surface::Overlay, &windows, Os::Windows);
    assert!(overlay.click_through && !overlay.title_bar && overlay.stack == Stack::Topmost);
    assert_eq!(window("w", "W", Surface::Overlay).plan(&windows, Os::Windows, Runtime::Web).frame, Frame::Native);
}

#[test]
fn modal_and_palette_placement() {
    let key = MonitorKey::new("DP-1", [1920, 1080]);
    let monitors = [Monitor::new(key.clone(), [0, 0], [1920, 1080], 1.0)];
    let mut parent = Placement::new([1200.0, 800.0], 1.0);
    parent.position_px = Some([100, 100]);
    parent.monitor = Some(key.clone());
    let around = Around { parent: &parent, monitors: &monitors, cascade_step: 24.0 };
    let at = |surface: Surface, size: [f32; 2], saved: Option<&Placement>, around: &Around<'_>| {
        window("w", "W", surface).place(saved, around, &Defaults::new(size, [100.0, 100.0]))
    };
    let mut saved = Placement::new([400.0, 200.0], 1.0);
    saved.position_px = Some([5, 5]);
    saved.monitor = Some(key.clone());

    assert_eq!(at(Surface::Modal, [400.0, 200.0], None, &around).position_px, Some([500, 400]));
    assert_eq!(at(Surface::Modal, [400.0, 200.0], Some(&saved), &around).position_px, Some([500, 400]));
    assert_eq!(at(Surface::Palette, [240.0, 480.0], None, &around).position_px, Some([1044, 116]));
    let mut far = Placement::new([240.0, 480.0], 1.0);
    far.position_px = Some([5000, 5000]);
    far.monitor = Some(key.clone());
    assert_eq!(at(Surface::Palette, [240.0, 480.0], Some(&far), &around).position_px, Some([1680, 600]));
    assert_eq!(at(Surface::Floating, [400.0, 300.0], None, &around).position_px, Some([124, 124]));

    let full = at(Surface::Fullscreen, [400.0, 300.0], None, &around);
    assert_eq!((full.fullscreen, full.monitor), (true, Some(key.clone())));
    let overlay = at(Surface::Overlay, [400.0, 300.0], None, &around);
    assert_eq!((overlay.position_px, overlay.normal.size), (Some([0, 0]), [1920.0, 1080.0]));

    let mut unplaced = parent.clone();
    unplaced.position_px = None;
    let around = Around { parent: &unplaced, monitors: &monitors, cascade_step: 24.0 };
    assert_eq!(at(Surface::Modal, [400.0, 200.0], None, &around).position_px, None);
}
