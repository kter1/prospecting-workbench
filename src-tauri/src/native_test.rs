//! Enabled only for the separate native test bundle. All data and network
//! services are isolated before any normal application commands can run.
use super::*;

fn qwen_enabled() -> bool {
    std::env::var("PROSPECTOR_NATIVE_QWEN").as_deref() == Ok("1")
}

pub(super) fn state(app: &tauri::App) -> Result<AppState, Box<dyn std::error::Error>> {
    if app.config().identifier != "org.prospectingworkbench.nativetest" || !cfg!(debug_assertions) {
        return Err("Native workflow tests require the isolated debug identifier.".into());
    }
    let dir = tempfile::Builder::new()
        .prefix("prospector-native-")
        .tempdir_in(std::env::var("PROSPECTOR_TEST_ROOT")?)?;
    let app_data_dir = dir.path().join("workspace");
    std::fs::create_dir(&app_data_dir)?;
    app.manage(dir);
    // No public HTTP. Local drafting is a separate, opt-in test.
    let offline = Client::builder()
        .proxy(reqwest::Proxy::all("http://127.0.0.1:0")?)
        .timeout(Duration::from_millis(300))
        .build()?;
    Ok(AppState {
        database: Arc::new(Mutex::new(Connection::open_in_memory()?)),
        project_id: "default".into(),
        client: offline.clone(),
        local_client: if qwen_enabled() {
            build_local_client()?
        } else {
            offline
        },
        app_data_dir,
        robots: Arc::default(),
        fetcher: Arc::new(Fixture),
    })
}

struct Fixture;
#[async_trait::async_trait]
impl research::Fetcher for Fixture {
    async fn fetch(&self, url: url::Url) -> AppResult<safety::FetchResult> {
        let (title, text) = match (url.host_str(), url.path()) {
            (_, "/robots.txt") => ("Robots", "User-agent: *\nAllow: /"),
            (Some("libertyplumbing.example"), "/") => (
                "Liberty Plumbing",
                concat!(
                    "Liberty Plumbing is a plumbing company in Philadelphia, Pennsylvania, United States.\n",
                    "We offer 24/7 emergency plumbing service across Philadelphia.\n",
                    "Call now and a licensed plumber will be on the way.\n",
                    "Book an appointment with our office today.\n",
                    "Email dispatch@libertyplumbing.example"
                ),
            ),
            (Some("harborfilms.example"), "/") => (
                "Harbor Films",
                concat!(
                    "Harbor Films is a television production company in Los Angeles, California, United States.\n",
                    "We produce original television series and develop scripted TV pilots.\n",
                    "Queries regarding screenplays for film and television are accepted via email only.\n",
                    "Include your logline in the body of the email. No attachments.\n",
                    "Queries@harborfilms.example"
                ),
            ),
            _ => return Err(AppError::Message("Source returned HTTP 404 Not Found.".into())),
        };
        Ok(safety::FetchResult {
            final_url: url,
            title: title.into(),
            text: text.into(),
            links: vec![],
            etag: None,
            modified_at: None,
            cached_at: None,
            tv_form: None,
            technologies: vec![],
        })
    }
}

pub(super) fn configure(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    // Run on every navigation, including a project switch. A page-finished
    // callback can miss a reload while the previous webview is being torn down.
    builder.plugin(
        tauri::plugin::Builder::<tauri::Wry>::new("native-flow")
            .js_init_script(include_str!("../../scripts/native-flow.js"))
            .build(),
    )
}

#[tauri::command]
pub(crate) fn e2e_report(app: AppHandle, message: String, status: String) -> bool {
    eprintln!("NATIVE {status} {message}");
    match status.as_str() {
        "pass" => app.exit(0),
        "step" => (),
        _ => app.exit(1),
    }
    qwen_enabled()
}
