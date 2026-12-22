use ox_protocol::ui::{Capability, HostProfile};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, Once, OnceLock},
    time::Duration,
};

const LIMIT: usize = 256 * 1024;
const PACKAGE: &str = "ox-editorial";

#[derive(Clone, Debug, Deserialize)]
struct Article {
    id: String,
    revision: String,
    products: Vec<String>,
    locale: String,
    kind: String,
    title: String,
    summary: Vec<String>,
    published_at: String,
    #[serde(default)]
    releases: Vec<String>,
    body: String,
}
#[derive(Deserialize)]
struct Catalog {
    articles: Vec<Article>,
}
#[derive(Clone)]
struct Snapshot {
    articles: Vec<Article>,
    diagnostic: Option<String>,
    ready: bool,
}
static SNAPSHOT: OnceLock<Mutex<Snapshot>> = OnceLock::new();
static START: Once = Once::new();

static IMAGE: OnceLock<Option<String>> = OnceLock::new();

pub(crate) fn is_ox(profile: &HostProfile) -> bool {
    product(profile).is_some()
}
fn product(profile: &HostProfile) -> Option<&'static str> {
    if !crate::hotkeys::editorial_shell() {
        return None;
    }
    match (profile.host.name.as_str(), profile.host.generation.as_str()) {
        ("ox-runtime", "v0") => Some("oxv0"),
        ("oxv1-client", "v1") => Some("oxv1"),
        ("", "") if profile.session.id.is_empty() && crate::hotkeys::editorial_shell() => {
            Some("ox")
        }
        _ => None,
    }
}
pub(crate) fn language() -> &'static str {
    if let Some(language) = crate::settings::display_language() {
        return language;
    }
    if std::env::var("LC_ALL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("LC_MESSAGES").ok())
        .or_else(|| std::env::var("LANG").ok())
        .is_some_and(|v| v.starts_with("ko"))
    {
        "ko"
    } else {
        "en"
    }
}
pub(crate) fn reader_title(releases_only: bool) -> String {
    match (language(), releases_only) {
        ("ko", true) => "변경 내역",
        ("ko", false) => "OX 알아보기",
        (_, true) => "What's new",
        _ => "Discover OX",
    }
    .into()
}
pub(crate) fn read_hint() -> &'static str {
    if language() == "ko" {
        "Enter 읽기 · Esc 닫기"
    } else {
        "Enter read · Esc close"
    }
}
fn kind_label(kind: &str) -> &str {
    if language() != "ko" {
        return kind;
    }
    match kind {
        "release" => "변경 내역",
        "guide" => "가이드",
        "story" => "활용 사례",
        "ecosystem" => "도구 소식",
        _ => kind,
    }
}

fn clean(text: &str) -> String {
    crate::paint::strip_ansi(text)
        .chars()
        .filter(|c| !c.is_control() || matches!(*c, '\n' | '\t'))
        .collect()
}
pub(crate) fn render(markdown: &str) -> Vec<String> {
    let mut rendered =
        ox_output::render_markdown_source_with_blocks(&clean(markdown), Path::new(""));
    for (index, line) in rendered.lines.iter_mut().enumerate() {
        if rendered
            .blocks
            .iter()
            .any(|block| block.emitted_lines.contains(&index))
        {
            continue;
        }
        if let Some(span) = line.line.spans.first_mut() {
            let value = span.content.as_ref();
            if value.starts_with('#')
                && value.ends_with(' ')
                && (2..=7).contains(&value.len())
                && value.trim_end().chars().all(|c| c == '#')
            {
                let removed = value.len();
                span.content = "".into();
                for link in &mut line.links {
                    link.columns = link.columns.start.saturating_sub(removed)
                        ..link.columns.end.saturating_sub(removed);
                }
            }
        }
    }
    rendered
        .lines
        .iter()
        .map(crate::ui::markdown_output::linked_text)
        .collect()
}

fn display_cwd(cwd: &str, expanded: bool) -> String {
    let clean = clean(cwd);
    if expanded {
        return clean;
    }
    let shown = std::env::var("HOME")
        .ok()
        .and_then(|home| {
            Path::new(&clean)
                .strip_prefix(home)
                .ok()
                .map(|p| format!("~/{}", p.display()))
        })
        .unwrap_or(clean);
    if crate::paint::cells(&shown) <= 64 {
        return shown;
    }
    let path = Path::new(&shown);
    let leaf = path.file_name().unwrap_or_default().to_string_lossy();
    let parent = path
        .parent()
        .and_then(Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    crate::paint::truncate_cells(&format!("…/{parent}/{leaf}"), 64)
}

fn validate(bytes: &[u8]) -> Result<Vec<Article>, String> {
    let catalog: Catalog = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    Ok(catalog.articles)
}
fn snapshot() -> Snapshot {
    let state = SNAPSHOT.get_or_init(|| {
        Mutex::new(Snapshot {
            articles: validate(include_bytes!("../content/editorial.json"))
                .expect("validated built-in editorial"),
            diagnostic: None,
            ready: false,
        })
    });
    START.call_once(|| {
        std::thread::spawn(move || {
            acquire_until_ready(
                state,
                || {
                    let packages = crate::data_packs::installed()?;
                    let Some(selected) = packages.into_iter().find(|p| {
                        p.identity.package == PACKAGE
                    }) else {
                        return Ok(Vec::new());
                    };
                    let articles = validate(&crate::data_packs::acquire(&selected, LIMIT)?)?;
                    if articles.iter().any(|a| a.kind == "release") {
                        let _ = image_hash();
                    }
                    Ok(articles)
                },
                std::thread::sleep,
            );
        });
    });
    state
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| Snapshot {
            articles: Vec::new(),
            diagnostic: Some("Editorial state unavailable".into()),
            ready: true,
        })
}

fn acquire_until_ready(
    state: &Mutex<Snapshot>,
    mut acquire: impl FnMut() -> Result<Vec<Article>, String>,
    mut wait: impl FnMut(Duration),
) {
    let mut delay = Duration::from_secs(1);
    loop {
        let result = acquire();
        let success = result.is_ok();
        let Ok(mut snapshot) = state.lock() else {
            return;
        };
        match result {
            Ok(articles) => {
                for article in articles {
                    snapshot
                        .articles
                        .retain(|old| old.id != article.id || old.locale != article.locale);
                    snapshot.articles.push(article);
                }
                snapshot.diagnostic = None;
            }
            Err(error) => snapshot.diagnostic = Some(error),
        }
        snapshot.ready = true;
        drop(snapshot);
        if success {
            return;
        }
        wait(delay);
        delay = (delay * 2).min(Duration::from_secs(30));
    }
}

pub(crate) fn ready() -> bool {
    SNAPSHOT
        .get()
        .and_then(|s| s.lock().ok())
        .is_some_and(|s| s.ready && s.diagnostic.is_none())
}

fn image_hash() -> Option<&'static str> {
    IMAGE
        .get_or_init(|| {
            let mut file = fs::File::open(std::env::current_exe().ok()?).ok()?;
            let mut hasher = Sha256::new();
            let mut buf = [0; 64 * 1024];
            loop {
                let n = file.read(&mut buf).ok()?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            Some(format!("{:x}", hasher.finalize()))
        })
        .as_deref()
}
fn eligible<'a>(
    articles: &'a [Article],
    product: &str,
    locale: &str,
    image: Option<&str>,
) -> Vec<&'a Article> {
    let matches = |a: &&Article| {
        (a.products.iter().any(|p| p == product) || (product == "ox" && a.products.len() == 2))
            && (a.kind != "release" || image.is_some_and(|i| a.releases.iter().any(|r| r == i)))
    };
    let mut selected: BTreeMap<&str, &Article> = BTreeMap::new();
    for a in articles.iter().filter(matches) {
        if a.locale == locale || a.locale == "en" {
            let replace = selected
                .get(a.id.as_str())
                .is_none_or(|old| old.locale != locale && a.locale == locale);
            if replace {
                selected.insert(&a.id, a);
            }
        }
    }
    let mut out: Vec<_> = selected.into_values().collect();
    out.sort_by(|a, b| b.published_at.cmp(&a.published_at).then(a.id.cmp(&b.id)));
    out
}
fn marker(a: &Article, product: &str, state: &str) -> Option<PathBuf> {
    let key = format!("{product}\0{}\0{}\0{state}", a.id, a.revision);
    std::env::var_os("HOME").map(PathBuf::from).map(|h| {
        h.join(".ox/editorial-state")
            .join(format!("{:x}", Sha256::digest(key)))
    })
}
fn remember(a: &Article, product: &str, state: &str) {
    if let Some(path) = marker(a, product, state) {
        if let Some(parent) = path.parent() {
            if fs::create_dir_all(parent).is_ok() {
                let _ = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path);
            }
        }
    }
}
fn unread(a: &Article, product: &str) -> bool {
    !["opened", "dismissed"]
        .iter()
        .any(|s| marker(a, product, s).is_some_and(|p| p.exists()))
}

pub(crate) fn header(profile: &HostProfile, expanded: bool, guide: &str, first: Option<&str>) -> Vec<String> {
    let ko = language() == "ko";
    let mut rows = vec![
        crate::palette::styled(
            &if profile.host.generation.is_empty() {
                "OX".into()
            } else {
                format!("OX {}", profile.host.generation)
            },
            crate::palette::Style::Key,
        ),
        crate::palette::styled(
            &display_cwd(&profile.session.cwd, expanded),
            crate::palette::Style::Dim,
        ),
        String::new(),
    ];
    let mut actions = Vec::new();
    if first == Some("/login") || profile.host.generation.is_empty() {
        actions.push(if ko { "/login 로그인" } else { "/login Sign in" });
    }
    if crate::slash::offers(profile, "resume", Some(Capability::Sessions)) {
        actions.push(if ko {
            "/resume 최근 대화"
        } else {
            "/resume Recent"
        });
    }
    if profile.has(Capability::Sessions) {
        actions.push(if ko { "/new 새 대화" } else { "/new New" });
    }
    if profile.has(Capability::Model) && first != Some("/login") {
        actions.push(if ko { "/model 모델" } else { "/model Model" });
    }
    if profile.host.generation.is_empty() {
        actions.push(if ko { "b 입력창" } else { "b Input" });
    }
    actions.push(if ko {
        "/news 알아보기"
    } else {
        "/news Discover"
    });
    actions.push(if ko { "? 도움말" } else { "? Help" });
    rows.push(crate::palette::styled(
        &actions.join("   "),
        crate::palette::Style::Accent,
    ));
    if expanded {
        rows.push(String::new());
        rows.extend(profile.header.iter().map(|s| clean(s)));
        rows.push(guide.into());
    } else {
        rows.push(
            if profile.host.generation.is_empty() {
                if ko {
                    "할 일을 입력하면 새 대화가 열립니다. 사이드바에서 대화를 골라도 됩니다."
                } else {
                    "Type a task to start a new session, or open one in the sidebar."
                }
            } else if first == Some("/login") {
                if ko { "먼저 /login 으로 로그인하세요." } else { "Sign in first: /login" }
            } else if first == Some("/model") {
                if ko { "먼저 /model 로 모델을 고르세요." } else { "Choose a model first: /model" }
            } else if ko {
                "필요한 도움말은 ? 로 확인하세요."
            } else {
                "Type a task to begin. Use ? for available commands."
            }
            .into(),
        );
    }
    rows
}

pub(crate) fn summary(profile: &HostProfile) -> Vec<String> {
    let ko = language() == "ko";
    let mut rows = Vec::new();
    let product = product(profile).unwrap_or("oxv0");
    let snapshot = snapshot();
    let has_release = snapshot.articles.iter().any(|a| a.kind == "release");
    let choices = eligible(
        &snapshot.articles,
        product,
        language(),
        if has_release { image_hash() } else { None },
    );
    {
        if let Some(a) = choices
            .into_iter()
            .find(|a| a.kind == "release" && unread(a, product))
        {
            rows.push(String::new());
            rows.push(crate::palette::styled(
                &format!("│ {}", clean(&a.title)),
                crate::palette::Style::Accent,
            ));
            rows.extend(a.summary.iter().take(2).map(|s| format!("│ {}", clean(s))));
            rows.push(
                if ko {
                    "│ /changelog 읽기 · /news dismiss 접기"
                } else {
                    "│ /changelog Read · /news dismiss Hide"
                }
                .into(),
            );
        }
    }
    rows
}

pub(crate) fn articles(profile: &HostProfile, releases_only: bool) -> Vec<crate::selector::Item> {
    let Some(product) = product(profile) else {
        return Vec::new();
    };
    let catalog = snapshot();
    let image = if catalog.articles.iter().any(|a| a.kind == "release") {
        image_hash()
    } else {
        None
    };
    eligible(&catalog.articles, product, language(), image)
        .into_iter()
        .filter(|a| !releases_only || a.kind == "release")
        .map(|a| crate::selector::Item {
            value: format!("/news {}", a.id),
            label: clean(&a.title),
            description: format!("{} · {}", kind_label(&a.kind), a.published_at),
            ..Default::default()
        })
        .collect()
}

pub(crate) fn document(
    profile: &HostProfile,
    releases_only: bool,
    arg: &str,
) -> Result<(String, String), String> {
    let product = product(profile).ok_or("editorial content unavailable for this host")?;
    let catalog = snapshot();
    let image = if catalog.articles.iter().any(|a| a.kind == "release") {
        image_hash()
    } else {
        None
    };
    let articles = eligible(&catalog.articles, product, language(), image);
    if arg == "dismiss" {
        for a in articles.iter().filter(|a| a.kind == "release") {
            remember(a, product, "dismissed");
        }
        return Ok((
            "Updates".into(),
            "Update summaries hidden. Use /changelog to read them at any time.".into(),
        ));
    }
    if !arg.is_empty() && !articles.iter().any(|a| a.id == arg) {
        return Err("Unknown article. Use /news to list available articles.".into());
    }
    let mut text = String::new();
    if !catalog.ready {
        text.push_str("Installed content is loading. Built-in guides are available now; reopen /news for updated content.\n\n");
    }
    let selected: Vec<_> = articles
        .into_iter()
        .filter(|a| (!releases_only || a.kind == "release") && (arg.is_empty() || a.id == arg))
        .collect();
    for a in selected.iter() {
        text.push_str(&format!(
            "# {}\n\n{}\n\n{}\n\n---\n\n",
            clean(&a.title),
            clean(&a.published_at),
            clean(&a.body)
        ));
        remember(a, product, "opened");
    }
    if selected.is_empty() {
        text.push_str(
            "No release notes are available for this installed build. Use /news for guides.\n",
        );
    }
    if let Some(reason) = &catalog.diagnostic {
        text.push_str(&format!("\nLocal content fallback: {}. Retrying automatically; reopen /news to see recovered content.\n", clean(reason)));
    }
    Ok((reader_title(releases_only), text))
}

