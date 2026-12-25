use crate::selector::{Item, Overlay};
use crate::workzone_packs::Snapshot;
use lib_presentation::workzone::PackRef;

pub(super) const SCOPE: &str = "workzone-packs";
pub(super) const PREVIEW_SCOPE: &str = "workzone-pack-preview";

pub(super) fn preview(snapshot: &Snapshot, reference: &PackRef) -> Result<Overlay, String> {
    use crate::selector::browser::{BrowserCategory, BrowserColumn, BrowserRow, BrowserView};
    let projected = snapshot.preview(reference)?;
    let rows: Vec<_> = [
        ("sample-model", "Reasoning model", "Models", "Example provider", "Current"),
        ("sample-fast", "Fast model", "Models", "Example provider", "Available"),
        ("sample-location", "Design workspace", "Locations", "/workspace/design", "Recent"),
        ("sample-unicode", "한글 project", "Locations", "/workspace/한글 project", "Recent"),
    ].into_iter().map(|(id, label, category, detail, status)| BrowserRow {
        id: id.into(), action: "preview-only".into(), label: label.into(),
        description: detail.into(), category: category.into(),
        cells: vec![detail.into(), status.into()], enabled: true,
        current: id == "sample-model", ..Default::default()
    }).collect();
    let view = BrowserView {
        context: format!("{} {} · Layout preview", projected.effective().name, projected.effective().version),
        categories: ["Models", "Locations"].into_iter().map(|label| BrowserCategory {
            id: label.into(), label: label.into(),
        }).collect(),
        columns: vec![BrowserColumn { id: "detail".into(), label: "Provider / directory".into(), width: 32, priority: 0 },
            BrowserColumn { id: "status".into(), label: "Status".into(), width: 16, priority: 1 }],
        rows, status: "Sample data only · Esc returns without applying".into(),
        primary_label: "Preview only".into(), empty_message: "No matching sample rows".into(),
        ..Default::default()
    };
    Ok(Overlay::value_menu("Workzone preview", vec![Item {
        label: "Sample".into(), value: "preview-only".into(), ..Default::default()
    }]).with_browser_pack(view, projected).scoped_to(PREVIEW_SCOPE))
}

pub(super) fn picker(snapshot: &Snapshot) -> Overlay {
    let effective = snapshot.effective().reference().to_string();
    let mut rows = vec![Item {
        label: format!("Using {} {}", snapshot.effective().name, snapshot.effective().version),
        description: "F2 previews · Enter saves a layout · Esc keeps the current selection".into(),
        ..Default::default()
    }];
    for problem in snapshot.diagnostics() {
        rows.push(Item { label: problem.clone(), ..Default::default() });
    }
    for choice in snapshot.choices() {
        let exact = choice.reference.to_string();
        let selected = snapshot.requested().unwrap_or(&effective) == exact;
        rows.push(Item {
            label: format!("{} {}{}", choice.pack.name, choice.pack.version,
                if selected { " · selected" } else { "" }),
            description: format!("{} · {}", match choice.pack.default_mode {
                lib_presentation::workzone::LayoutMode::Compact => "Compact by default",
                lib_presentation::workzone::LayoutMode::Browser => "Browser by default",
            }, choice.source),
            help: "Changes the layout of model and location pickers. Enter saves; Esc keeps the current layout.".into(),
            copy: exact.clone(),
            value: exact,
            ..Default::default()
        });
    }
    let mut overlay = Overlay::value_menu("Workzone packs", rows).scoped_to(SCOPE);
    overlay.select_value(snapshot.requested().unwrap_or(&effective));
    overlay
}

