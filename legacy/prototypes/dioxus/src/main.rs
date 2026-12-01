//! Halite app, Phase 0 prototype with Dioxus: the same three screens as the Slint
//! prototype (codes with a countdown, add from an `otpauth://` link, settings), on the
//! shared `halite-app-core`. Rendered by the platform's WebView.

use std::time::Duration;

use dioxus::prelude::*;
use halite_app_core::{Accounts, unix_now};

static CSS: Asset = asset!("/assets/app.css");

/// Measurement builds (`HALITE_PROTO_DEMO=1` at build time) open on the 200 demo accounts.
const START_WITH_DEMO: bool = option_env!("HALITE_PROTO_DEMO").is_some();

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Codes,
    Add,
    Settings,
}

#[derive(Clone, PartialEq, Eq)]
struct Row {
    id: u64,
    title: String,
    account: String,
    code: String,
    digits: String,
}

fn main() {
    dioxus::launch(App);
}

#[component]
#[allow(clippy::too_many_lines)] // One screen per branch; fine for a prototype.
fn App() -> Element {
    let mut page = use_signal(|| Page::Codes);
    let mut accounts = use_signal(Accounts::default);
    let demo_accounts = use_hook(|| Accounts::demo(200));
    let mut demo = use_signal(|| START_WITH_DEMO);
    let mut hide_codes = use_signal(|| false);
    let mut revealed = use_signal(|| None::<u64>);
    let mut theme = use_signal(|| "system".to_owned());
    let mut toast = use_signal(String::new);
    let mut uri = use_signal(String::new);
    let mut add_error = use_signal(String::new);
    let mut now = use_signal(unix_now);

    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            now.set(unix_now());
        }
    });
    // Codes only change on the 30-second boundary: the list re-renders then, not every tick.
    let step = use_memo(move || now() / 30);
    let rows = use_memo(move || {
        let at = step() * 30;
        let list = if demo() { demo_accounts.clone() } else { accounts.read().clone() };
        list.items()
            .iter()
            .map(|a| {
                let c = a.code_at(at);
                Row { id: a.id, title: a.title().to_owned(), account: a.account.clone(), code: c.display, digits: c.digits }
            })
            .collect::<Vec<_>>()
    });
    let seconds_left = 30 - now() % 30;
    let urgent = seconds_left <= 5;

    let mut show_toast = move |text: String| {
        toast.set(text);
        spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            toast.set(String::new());
        });
    };
    let mut add = move || {
        let added = accounts.write().add_uri(&uri.read());
        match added {
            Ok(_) => {
                demo.set(false);
                uri.set(String::new());
                add_error.set(String::new());
                page.set(Page::Codes);
                show_toast("Account added".into());
            }
            Err(e) => add_error.set(e.to_string()),
        }
    };
    let copy = move |digits: String| {
        spawn(async move {
            // The WebView's clipboard: allowed only from a user gesture in a secure context.
            let js = format!("try {{ await navigator.clipboard.writeText('{digits}'); return 'ok'; }} catch (e) {{ return String(e); }}");
            let answer = document::eval(&js).await.map_or_else(|e| e.to_string(), |v| v.as_str().unwrap_or("").to_owned());
            show_toast(if answer == "ok" { "Code copied".into() } else { format!("Copying failed: {answer}") });
        });
    };

    rsx! {
        document::Stylesheet { href: CSS }
        document::Meta { name: "viewport", content: "width=device-width, initial-scale=1, viewport-fit=cover" }
        div { class: "app", "data-theme": "{theme}",
            match page() {
                Page::Codes => rsx! {
                    header { class: "bar",
                        h1 { "Codes" }
                        button { class: "text", onclick: move |_| { add_error.set(String::new()); page.set(Page::Add); }, "Add" }
                        button { class: "text", onclick: move |_| page.set(Page::Settings), "Settings" }
                    }
                    div {
                        class: "countdown",
                        role: "progressbar",
                        "aria-label": "Codes change in {seconds_left} seconds",
                        "aria-valuemin": "0",
                        "aria-valuemax": "30",
                        "aria-valuenow": "{seconds_left}",
                        div { class: if urgent { "fill urgent" } else { "fill" }, style: "width: {seconds_left * 100 / 30}%" }
                    }
                    if rows.read().is_empty() {
                        div { class: "empty",
                            h2 { "No accounts yet" }
                            p { "When a service offers two-factor sign-in, add its setup link or QR code here." }
                            button { class: "primary", onclick: move |_| { add_error.set(String::new()); page.set(Page::Add); }, "Add an account" }
                        }
                    } else {
                        ul { class: "codes",
                            for row in rows.read().iter().cloned() {
                                li { key: "{row.id}",
                                    button {
                                        class: "row",
                                        "aria-label": if hide_codes() && revealed() != Some(row.id) { format!("{}, {}, code hidden", row.title, row.account) } else { format!("{}, {}, code {}", row.title, row.account, row.code) },
                                        onclick: {
                                            let digits = row.digits.clone();
                                            move |_| {
                                                if hide_codes() && revealed() != Some(row.id) {
                                                    revealed.set(Some(row.id));
                                                } else {
                                                    copy(digits.clone());
                                                }
                                            }
                                        },
                                        span { class: "names",
                                            span { class: "title", "{row.title}" }
                                            span { class: "account", "{row.account}" }
                                        }
                                        span { class: if urgent { "code urgent" } else { "code" },
                                            if hide_codes() && revealed() != Some(row.id) { "••• •••" } else { "{row.code}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
                Page::Add => rsx! {
                    header { class: "bar",
                        h1 { "Add an account" }
                        button { class: "text", onclick: move |_| page.set(Page::Codes), "Cancel" }
                    }
                    form { class: "content", onsubmit: move |e| { e.prevent_default(); add(); },
                        p { class: "muted", "Paste the setup link (it starts with otpauth://) that the service shows next to its QR code." }
                        label { r#for: "uri", class: "visually-hidden", "Setup link" }
                        input {
                            id: "uri",
                            r#type: "url",
                            placeholder: "otpauth://totp/…",
                            autocomplete: "off",
                            autocapitalize: "off",
                            spellcheck: "false",
                            value: "{uri}",
                            oninput: move |e| uri.set(e.value()),
                        }
                        if !add_error.read().is_empty() {
                            p { class: "error", role: "alert", "{add_error}" }
                        }
                        button { class: "primary", r#type: "submit", disabled: uri.read().is_empty(), "Add account" }
                        button {
                            class: "secondary",
                            r#type: "button",
                            onclick: move |_| show_toast("Scanning needs camera access (planned for M1)".into()),
                            "Scan a QR code"
                        }
                    }
                },
                Page::Settings => rsx! {
                    header { class: "bar",
                        h1 { "Settings" }
                        button { class: "text", onclick: move |_| page.set(Page::Codes), "Done" }
                    }
                    div { class: "settings",
                        label { class: "setting",
                            span { class: "label", "Appearance" }
                            select {
                                value: "{theme}",
                                onchange: move |e| theme.set(e.value()),
                                option { value: "system", "Follow system" }
                                option { value: "light", "Light" }
                                option { value: "dark", "Dark" }
                            }
                        }
                        label { class: "setting",
                            span { class: "label", "Hide codes until tapped"
                                span { class: "hint", "Useful when others can see your screen." }
                            }
                            input { r#type: "checkbox", role: "switch", checked: hide_codes(), onchange: move |e| { hide_codes.set(e.checked()); revealed.set(None); } }
                        }
                        label { class: "setting",
                            span { class: "label", "Show 200 demo accounts"
                                span { class: "hint", "Made-up accounts for testing how the list scrolls." }
                            }
                            input { r#type: "checkbox", role: "switch", checked: demo(), onchange: move |e| demo.set(e.checked()) }
                        }
                        p { class: "about", "Halite {env!(\"CARGO_PKG_VERSION\")} (Dioxus prototype). Dioxus is MIT/Apache-2.0 licensed." }
                    }
                },
            }
            if !toast.read().is_empty() {
                div { class: "toast", role: "status", "{toast}" }
            }
        }
    }
}
