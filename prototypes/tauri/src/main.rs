//! Halite app, Phase 0 prototype with Tauri: the UI half (Leptos, WebAssembly). Same
//! screens and markup as the Dioxus prototype; data comes from the native core through
//! Tauri commands (`codes`, `add_uri`, `set_demo`, `copy_code`).

use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], catch)]
    async fn invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
struct Row {
    id: u64,
    title: String,
    account: String,
    code: String,
}

#[derive(Deserialize)]
struct Codes {
    rows: Vec<Row>,
    demo: bool,
}

#[derive(Serialize)]
struct UriArgs<'a> {
    uri: &'a str,
}

#[derive(Serialize)]
struct DemoArgs {
    on: bool,
}

#[derive(Serialize)]
struct IdArgs {
    id: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Codes,
    Add,
    Settings,
}

fn now_secs() -> u64 {
    // Whole seconds since the epoch; the f64 holds them exactly for millennia.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let secs = (js_sys::Date::now() / 1000.0) as u64;
    secs
}

async fn call<A: Serialize>(cmd: &str, args: &A) -> Result<JsValue, String> {
    let args = serde_wasm_bindgen::to_value(args).map_err(|e| e.to_string())?;
    invoke(cmd, args).await.map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

fn main() {
    mount_to_body(App);
}

#[component]
#[allow(clippy::too_many_lines)] // One screen per branch; fine for a prototype.
fn App() -> impl IntoView {
    let page = RwSignal::new(Page::Codes);
    let rows = RwSignal::new(Vec::<Row>::new());
    let demo = RwSignal::new(false);
    let hide_codes = RwSignal::new(false);
    let revealed = RwSignal::new(None::<u64>);
    let theme = RwSignal::new("system".to_owned());
    let toast = RwSignal::new(String::new());
    let uri = RwSignal::new(String::new());
    let add_error = RwSignal::new(String::new());
    let now = RwSignal::new(now_secs());
    let last_step = StoredValue::new(0_u64);

    let reload = move || {
        spawn_local(async move {
            if let Ok(v) = call("codes", &()).await
                && let Ok(c) = serde_wasm_bindgen::from_value::<Codes>(v)
            {
                demo.set(c.demo);
                rows.set(c.rows);
            }
        });
    };
    // The clock ticks every 250 ms; on a new 30-second step, fetch the new codes (one
    // round trip to the core per step). The first tick also does the first load.
    set_interval(
        move || {
            let secs = now_secs();
            now.set(secs);
            if last_step.get_value() != secs / 30 {
                last_step.set_value(secs / 30);
                reload();
            }
        },
        Duration::from_millis(250),
    );
    reload();

    let show_toast = move |text: String| {
        toast.set(text);
        set_timeout(move || toast.set(String::new()), Duration::from_secs(3));
    };
    let add = move || {
        spawn_local(async move {
            match call("add_uri", &UriArgs { uri: &uri.get_untracked() }).await {
                Ok(_) => {
                    uri.set(String::new());
                    add_error.set(String::new());
                    page.set(Page::Codes);
                    reload();
                    show_toast("Account added".into());
                }
                Err(e) => add_error.set(e),
            }
        });
    };
    let copy = move |id: u64| {
        spawn_local(async move {
            match call("copy_code", &IdArgs { id }).await {
                Ok(_) => show_toast("Code copied".into()),
                Err(e) => show_toast(format!("Copying failed: {e}")),
            }
        });
    };
    let seconds_left = move || 30 - now.get() % 30;
    let urgent = move || seconds_left() <= 5;
    let open_add = move |_| {
        add_error.set(String::new());
        page.set(Page::Add);
    };

    let codes_page = move || {
        view! {
            <header class="bar">
                <h1>"Codes"</h1>
                <button class="text" on:click=open_add>"Add"</button>
                <button class="text" on:click=move |_| page.set(Page::Settings)>"Settings"</button>
            </header>
            <div
                class="countdown"
                role="progressbar"
                aria-label=move || format!("Codes change in {} seconds", seconds_left())
                aria-valuemin="0"
                aria-valuemax="30"
                aria-valuenow=move || seconds_left().to_string()
            >
                <div class=move || if urgent() { "fill urgent" } else { "fill" } style:width=move || format!("{}%", seconds_left() * 100 / 30)></div>
            </div>
            <Show
                when=move || !rows.with(Vec::is_empty)
                fallback=move || view! {
                    <div class="empty">
                        <h2>"No accounts yet"</h2>
                        <p>"When a service offers two-factor sign-in, add its setup link or QR code here."</p>
                        <button class="primary" on:click=open_add>"Add an account"</button>
                    </div>
                }
            >
                <ul class="codes">
                    <For each=move || rows.get() key=|r| (r.id, r.code.clone()) let:row>
                        {
                            let id = row.id;
                            let hidden = move || hide_codes.get() && revealed.get() != Some(id);
                            let (title, account, code) = (row.title.clone(), row.account.clone(), row.code.clone());
                            let label = {
                                let (t, a, c) = (title.clone(), account.clone(), code.clone());
                                move || if hidden() { format!("{t}, {a}, code hidden") } else { format!("{t}, {a}, code {c}") }
                            };
                            view! {
                                <li>
                                    <button class="row" aria-label=label on:click=move |_| if hidden() { revealed.set(Some(id)) } else { copy(id) }>
                                        <span class="names">
                                            <span class="title">{title}</span>
                                            <span class="account">{account}</span>
                                        </span>
                                        <span class=move || if urgent() { "code urgent" } else { "code" }>
                                            {move || if hidden() { "••• •••".to_owned() } else { code.clone() }}
                                        </span>
                                    </button>
                                </li>
                            }
                        }
                    </For>
                </ul>
            </Show>
        }
    };

    let add_page = move || {
        view! {
            <header class="bar">
                <h1>"Add an account"</h1>
                <button class="text" on:click=move |_| page.set(Page::Codes)>"Cancel"</button>
            </header>
            <form class="content" on:submit=move |ev| { ev.prevent_default(); add(); }>
                <p class="muted">"Paste the setup link (it starts with otpauth://) that the service shows next to its QR code."</p>
                <label for="uri" class="visually-hidden">"Setup link"</label>
                <input
                    id="uri"
                    type="url"
                    placeholder="otpauth://totp/…"
                    autocomplete="off"
                    autocapitalize="off"
                    spellcheck="false"
                    prop:value=move || uri.get()
                    on:input=move |ev| uri.set(event_target_value(&ev))
                />
                <Show when=move || !add_error.with(String::is_empty)>
                    <p class="error" role="alert">{move || add_error.get()}</p>
                </Show>
                <button class="primary" type="submit" disabled=move || uri.with(String::is_empty)>"Add account"</button>
                <button class="secondary" type="button" on:click=move |_| show_toast("Scanning would use Tauri's barcode-scanner plugin (M1)".into())>
                    "Scan a QR code"
                </button>
            </form>
        }
    };

    let settings_page = move || {
        view! {
            <header class="bar">
                <h1>"Settings"</h1>
                <button class="text" on:click=move |_| page.set(Page::Codes)>"Done"</button>
            </header>
            <div class="settings">
                <label class="setting">
                    <span class="label">"Appearance"</span>
                    <select prop:value=move || theme.get() on:change=move |ev| theme.set(event_target_value(&ev))>
                        <option value="system">"Follow system"</option>
                        <option value="light">"Light"</option>
                        <option value="dark">"Dark"</option>
                    </select>
                </label>
                <label class="setting">
                    <span class="label">"Hide codes until tapped"<span class="hint">"Useful when others can see your screen."</span></span>
                    <input type="checkbox" role="switch" prop:checked=move || hide_codes.get() on:change=move |ev| { hide_codes.set(event_target_checked(&ev)); revealed.set(None); } />
                </label>
                <label class="setting">
                    <span class="label">"Show 200 demo accounts"<span class="hint">"Made-up accounts for testing how the list scrolls."</span></span>
                    <input
                        type="checkbox"
                        role="switch"
                        prop:checked=move || demo.get()
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            spawn_local(async move {
                                let _ = call("set_demo", &DemoArgs { on }).await;
                                reload();
                            });
                        }
                    />
                </label>
                <p class="about">{format!("Halite {} (Tauri + Leptos prototype). Tauri and Leptos are MIT/Apache-2.0 licensed.", env!("CARGO_PKG_VERSION"))}</p>
            </div>
        }
    };

    view! {
        <div class="app" data-theme=move || theme.get()>
            {move || match page.get() {
                Page::Codes => codes_page().into_any(),
                Page::Add => add_page().into_any(),
                Page::Settings => settings_page().into_any(),
            }}
            <Show when=move || !toast.with(String::is_empty)>
                <div class="toast" role="status">{move || toast.get()}</div>
            </Show>
        </div>
    }
}
