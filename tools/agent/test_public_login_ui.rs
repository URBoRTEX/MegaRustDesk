//! Native Sciter fixture for the actual main window document and its login controls.
use sciter::dom::event::BEHAVIOR_EVENTS;
use sciter::dom::{Element, ELEMENT_AREAS};
use sciter::types::{HWINDOW, LOAD_RESULT, OUTPUT_SEVERITY, OUTPUT_SUBSYTEMS, RECT, SCN_LOAD_DATA};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::time::{Duration, Instant};

const PROVIDERS: [(&str, &str); 3] = [
    ("#public-google", "google"),
    ("#public-github", "github"),
    ("#public-microsoft", "microsoft"),
];

#[repr(C)]
struct Message {
    hwnd: HWINDOW,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}

#[link(name = "user32")]
extern "system" {
    fn PeekMessageW(msg: *mut Message, hwnd: *mut c_void, first: u32, last: u32, flags: u32)
        -> i32;
    fn TranslateMessage(msg: *const Message) -> i32;
    fn DispatchMessageW(msg: *const Message) -> isize;
}

fn pump_messages() {
    // The test process owns the only window. Dispatch timers on its own message queue.
    unsafe {
        let mut message = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, 1) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[derive(Clone, Default)]
struct FixtureHost(Rc<RefCell<Vec<String>>>);

impl sciter::HostHandler for FixtureHost {
    fn on_data_load(&mut self, data: &mut SCN_LOAD_DATA) -> Option<LOAD_RESULT> {
        let uri = sciter::utf::w2s(data.uri);
        if uri.starts_with("sciter:") || uri.starts_with("data:") {
            return None;
        }
        self.0
            .borrow_mut()
            .push(format!("unexpected resource load: {uri}"));
        Some(LOAD_RESULT::LOAD_DISCARD)
    }

    fn on_debug_output(
        &mut self,
        subsystem: OUTPUT_SUBSYTEMS,
        severity: OUTPUT_SEVERITY,
        message: &str,
    ) {
        if severity == OUTPUT_SEVERITY::ERROR && !message.is_empty() {
            self.0
                .borrow_mut()
                .push(format!("{subsystem:?}: {message}"));
        }
    }
}

struct Ui<'a> {
    window: &'a sciter::Window,
    host: FixtureHost,
}

impl Ui<'_> {
    fn value(&self, script: &str) -> sciter::Value {
        let result = self.window.get_host().eval_script(script);
        self.assert_no_errors();
        result.unwrap_or_else(|error| panic!("{script}: {error:?}"))
    }

    fn check(&self, script: &str) {
        assert_eq!(self.value(script).to_bool(), Some(true), "{script}");
    }

    fn assert_no_errors(&self) {
        let errors = self.host.0.borrow();
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }

    fn until(&self, script: &str) {
        self.wait_for(script, || self.value(script).to_bool() == Some(true));
    }

    fn wait_for(&self, description: &str, condition: impl Fn() -> bool) {
        let timeout = Instant::now() + Duration::from_secs(5);
        loop {
            pump_messages();
            if condition() {
                return;
            }
            assert!(Instant::now() < timeout, "timed out: {description}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn element(&self, selector: &str) -> Option<Element> {
        self.window
            .get_host()
            .get_root()
            .unwrap()
            .find_first(selector)
            .unwrap()
    }

    fn enabled(&self, selector: &str) -> bool {
        self.value(&format!(
            "!!$({selector}) && $({selector}).style#display != 'none' && !$({selector}).state.disabled"
        )).to_bool().unwrap()
    }

    fn click(&self, selector: &str) {
        self.element(selector)
            .unwrap_or_else(|| panic!("missing click target {selector}"))
            .send_event(BEHAVIOR_EVENTS::BUTTON_CLICK, None, None)
            .unwrap();
        pump_messages();
        self.assert_no_errors();
    }

    fn rect(&self, selector: &str) -> RECT {
        self.window
            .get_host()
            .get_root()
            .unwrap()
            .update(true)
            .unwrap();
        let target = self
            .element(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        target
            .get_location(ELEMENT_AREAS::BORDER_BOX as u32)
            .unwrap()
    }

    fn inside(&self, child: &str, parent: &str) {
        let inner = self.rect(child);
        let outer = self.rect(parent);
        assert!(
            inner.left >= outer.left
                && inner.top >= outer.top
                && inner.right <= outer.right
                && inner.bottom <= outer.bottom
                && inner.right > inner.left
                && inner.bottom > inner.top,
            "{child} {inner:?} outside {parent} {outer:?}"
        );
    }

    fn text_fits(&self, selector: &str) {
        self.window
            .get_host()
            .get_root()
            .unwrap()
            .update(true)
            .unwrap();
        let element = self.element(selector).unwrap();
        let area = element
            .get_location(ELEMENT_AREAS::CONTENT_BOX as u32)
            .unwrap();
        let width = (area.right - area.left) as f32;
        let height = (area.bottom - area.top) as f32;
        let mut layout = sciter::graphics::Text::create(&element, &element.get_text()).unwrap();
        layout.set_box((width, 10_000.0)).unwrap();
        let metrics = layout.get_metrics().unwrap();
        assert!(
            metrics.min_width <= width + 1.0 && metrics.height <= height + 1.0,
            "{selector} text {:.1}x{:.1} overflows {width}x{height}",
            metrics.min_width,
            metrics.height
        );
    }
}

const STUB: &str = r#"
    var fixtureOptions = {"allow-remote-config-modification":"Y"};
    var fixtureLocal = {};
    var fixtureCalls = [];
    var fixtureRequests = [];
    var fixtureBook = {data: JSON.stringify({tags:[],peers:[{id:"fixture-a"}]})};
    var fixtureReplyCount = 0;
    var fixturePolls = [0,0,0,0,0,0,0];
    var fixtureUseHttp = false;
    var fixturePassword = "fixture-only";
    var fixturePublic = true;
    var fixturePortable = true;
    var fixtureState = "idle";
    var fixtureRemote = "";
    var fixtureDesktopAvailable = false;
    var fixtureDesktopRegistered = false;
    var fixtureDesktopStatus = "opened";
    var fixtureDesktopCalls = [];
    var fixtureSize = [10,10,FIXTURE_WIDTH,FIXTURE_HEIGHT];
    var fixtureHandler = {
        get_size: function(){return fixtureSize;}, closing: function(){},
        get_uuid: function(){return "synthetic-uuid";},
        agent_post_account: function(url,body,header){
            if (!fixtureUseHttp || fixturePublic) throw "Unexpected account request";
            fixtureRequests.push({url:url,body:body,header:header,reply:" "});
            return fixtureRequests.length;
        },
        agent_poll_account: function(id) {
            fixturePolls[id-1]++;
            var reply = fixtureRequests[id-1].reply;
            if (reply != " ") fixtureReplyCount++;
            return reply;
        },
        t: function(key){return key;}, get_connect_status: function(){return [1,true,""];},
        get_option: function(key){return fixtureOptions[key] || "";},
        set_option: function(key,value){fixtureOptions[key]=value;},
        get_local_option: function(key){return fixtureLocal[key] || "";},
        set_local_option: function(key,value){fixtureLocal[key]=value;},
        using_public_server: function(){return fixturePublic;},
        is_agent_portable: function(){return fixturePortable;},
        get_id: function(){return "101202303";}, get_remote_id: function(){return fixtureRemote;},
        set_remote_id: function(id){fixtureRemote=id;},
        handle_relay_id: function(id){return id.length >= 2 && id.substr(id.length-2) == "/r" ? id.substr(0,id.length-2) : id;},
        new_remote: function(id,type,relay){fixtureCalls.push(type+":"+id+":"+relay);},
        is_can_screen_recording: function(){return true;}, is_process_trusted: function(){return true;},
        is_installed: function(){return false;}, is_login_wayland: function(){return false;},
        current_is_wayland: function(){return false;}, is_ok_change_id: function(){return false;},
        has_hwcodec: function(){return false;}, has_vram: function(){return false;},
        support_remove_wallpaper: function(){return false;}, get_app_name: function(){return "MegaRustDesk";},
        get_langs: function(){return "[]";}, get_recent_sessions: function(){return [];},
        agent_update_status: function(){return '{"state":"idle","version":"fixture","action":"check"}';},
        agent_update_check: function(){fixtureCalls.push("check-update");},
        has_valid_2fa: function(){return false;},
        temporary_password: function(){return fixturePassword;},
        update_temporary_password: function(){fixturePassword="fixture-refreshed";fixtureCalls.push("refresh-password");},
        permanent_password: function(){return "";}, get_error: function(){return "";},
        get_software_update_url: function(){return "";}, recent_sessions_updated: function(){return false;},
        check_mouse_time: function(){}, get_mouse_time: function(){return 0;},
        agent_login_status: function(){return fixturePublic ? fixtureState : "private";},
        agent_login_start: function(provider){fixtureCalls.push("start:"+provider);fixtureState="opening";return "opening";},
        agent_login_cancel: function(){fixtureCalls.push("cancel");fixtureState="idle";return "idle";},
        agent_login_logout: function(){fixtureCalls.push("logout");fixtureState="idle";return "idle";},
        agent_desktop_available: function(){return fixtureDesktopAvailable;},
        agent_desktop_open: function(id){
            fixtureDesktopCalls.push(id);
            if (!fixtureDesktopRegistered || (id && id != "780654321")) return "unmatched";
            if (fixtureDesktopStatus == "throw") throw "Fixture desktop failure";
            return fixtureDesktopStatus;
        },
        open_url: function(){throw "Unexpected browser launch";},
        get_api_server: function(){
            if(fixturePublic) throw "Public login tried to use the private API";
            return "https://fixture.invalid";
        }
    };
"#;

fn load_document(width: i32, height: i32, dark: bool) -> String {
    let read = |name| std::fs::read_to_string(format!("src/ui/{name}")).unwrap();
    let theme = if dark { "darktheme" } else { "" };
    let mode = if dark { "Y" } else { "" };
    let common = read("common.tis");
    let handler = "var handler = $(#handler) || view;";
    assert!(
        common.contains(handler),
        "main native-handler injection point moved"
    );
    let common = common.replacen(handler, "var handler = fixtureHandler;", 1);
    let stub = STUB
        .replace("FIXTURE_WIDTH", &width.to_string())
        .replace("FIXTURE_HEIGHT", &height.to_string());
    format!(
        r#"<html class="{theme}"><head><meta charset="utf-8"><style>{}{}</style>
        <script type="text/tiscript">
        {stub}
        fixtureOptions["allow-darktheme"] = "{mode}";
        {common}
        {}
        {}
        {}
        </script></head><body></body></html>"#,
        read("common.css"),
        read("index.css"),
        read("msgbox.tis"),
        read("ab.tis"),
        read("index.tis")
    )
}

fn test_neighbors(ui: &Ui) {
    ui.check("!!$(#myid) && !!$(#sessions-type)");
    ui.until("$(.password input).value == 'fixture-only'");
    ui.check("$(#remote_id).value = '123 456 789'; true");
    ui.click("#connect");
    ui.click("#file-transfer");
    ui.click("#agent-update-action");
    ui.check("fixtureCalls.join('|') == 'connect:123456789:false|file-transfer:123456789:false|check-update'");
    ui.check("msgbox('input-password','Password','Fixture only'); true");
    ui.until("!!$(#msgbox input[type=password])");
    ui.check("closeMsgbox(); !$(#msgbox input[type=password]) && !!$(#remote_id)");
    ui.check("fixtureCalls = []; true");
    ui.inside("#connect", ".card-connect");
    ui.inside("#file-transfer", ".card-connect");
    ui.inside("#agent-update-action", ".left-pane");
    ui.text_fits("#agent-update-action");
}

fn test_personal_desktop(ui: &Ui) {
    let button = "#agent-desktop-open";
    let failure = "$(#msgbox).text.indexOf('Не удалось открыть личный RDP.') >= 0";
    assert!(!ui.enabled(button));
    ui.check("fixtureDesktopCalls = []; fixtureDesktopAvailable = true; fixtureDesktopRegistered = true; app.update(); true");
    ui.until("!!$(#agent-desktop-open)");
    ui.inside(button, ".card-connect");
    ui.text_fits(button);
    ui.check("$(#remote_id).value = '123 456 789'; true");
    ui.click(button);
    ui.check("fixtureDesktopCalls.length == 1 && fixtureDesktopCalls[0] == '' && fixtureCalls.length == 0 && $(#remote_id).value == '123 456 789'");

    ui.check("$(#remote_id).value = '780 654 321'; true");
    ui.click("#connect");
    ui.check("fixtureDesktopCalls[1] == '780654321' && fixtureCalls.length == 0 && fixtureRemote == '123456789'");
    ui.click("#file-transfer");
    ui.check("fixtureDesktopCalls.length == 2 && fixtureCalls.join('|') == 'file-transfer:780654321:false'");
    ui.check("createNewConnect('780 654 321/r', 'connect'); fixtureDesktopCalls.length == 2 && fixtureCalls[1] == 'connect:780654321:true'");
    ui.check("createNewConnect('780 654 321', 'rdp'); fixtureDesktopCalls.length == 2 && fixtureCalls[2] == 'rdp:780654321:false'");
    ui.check("createNewConnect('fixture.invalid', 'connect'); fixtureDesktopCalls.length == 2 && fixtureCalls[3] == 'connect:fixture.invalid:false'");
    ui.check("createNewConnect('123 456 789', 'connect'); fixtureDesktopCalls[2] == '123456789' && fixtureCalls[4] == 'connect:123456789:false'");
    ui.check("createNewConnect('  ', 'connect'); fixtureDesktopCalls.length == 3 && fixtureCalls.length == 5");
    ui.check("createNewConnect('101 202 303', 'connect'); fixtureDesktopCalls.length == 3 && fixtureCalls.length == 5");
    ui.until("$(#msgbox).text.indexOf('You cannot connect to your own computer') >= 0");
    ui.check("closeMsgbox(); true");

    for (count, status) in ["blocked", "throw", "unknown"].iter().enumerate() {
        ui.check(&format!("fixtureDesktopStatus = '{status}'; $(#remote_id).value = '780 654 321'; true"));
        ui.click("#connect");
        ui.until(failure);
        ui.check(&format!("fixtureDesktopCalls.length == {} && fixtureCalls.length == 5 && fixtureRemote == '123456789'", count + 4));
        ui.check("closeMsgbox(); true");
    }

    ui.check("fixtureDesktopRegistered = false; true");
    ui.click(button);
    ui.until(failure);
    ui.check("fixtureDesktopCalls.length == 7 && fixtureDesktopCalls[6] == '' && fixtureCalls.length == 5");
    ui.check("closeMsgbox(); fixtureDesktopRegistered = true; fixtureDesktopStatus = 'blocked'; fixtureDesktopAvailable = false; app.update(); true");
    ui.until("!$(#agent-desktop-open)");
    ui.check("$(#remote_id).value = '780 654 321'; true");
    ui.click("#connect");
    ui.until(failure);
    ui.check("fixtureDesktopCalls.length == 8 && fixtureCalls.length == 5");
    ui.check("closeMsgbox(); fixtureDesktopAvailable = true; fixturePublic = false; true");
    ui.until("!using_public_server && !$(#agent-desktop-open)");
    ui.click("#connect");
    ui.check("fixtureDesktopCalls.length == 8 && fixtureCalls[5] == 'connect:780654321:false'");
    ui.check("fixturePublic = true; true");
    ui.until("using_public_server && !!$(#agent-desktop-open)");

    ui.check("fixturePortable = false; app.update(); true");
    ui.until("!$(#agent-desktop-open)");
    ui.click("#connect");
    ui.check("fixtureDesktopCalls.length == 8 && fixtureCalls[6] == 'connect:780654321:false'");
    ui.check("fixturePortable = true; fixtureHandler.agent_desktop_available = undefined; fixtureHandler.agent_desktop_open = undefined; app.update(); true");
    ui.until("!$(#agent-desktop-open)");
    ui.click("#connect");
    ui.check("fixtureDesktopCalls.length == 8 && fixtureCalls[7] == 'connect:780654321:false'");
    ui.check("fixtureCalls = []; fixtureRemote = '123456789'; app.update(); true");
    ui.until("agent_login_state == 'idle' && !!$(#public-google) && $(#remote_id).value == '123 456 789'");
}

fn test_login(ui: &Ui) {
    let login = "#public-login";
    let providers_enabled = |ui: &Ui| PROVIDERS.iter().all(|(selector, _)| ui.enabled(selector));
    ui.inside(login, ".card-connect");
    assert!(ui.rect(".right-buttons").bottom <= ui.rect(login).top);
    assert!(providers_enabled(ui));
    ui.check("login(); view.focus == $(#public-google) && fixtureCalls.length == 0");
    let status_text = || ui.element("#public-status").unwrap().get_text();
    let idle = status_text();
    for (selector, provider) in PROVIDERS {
        ui.inside(selector, login);
        ui.text_fits(selector);
        ui.click(selector);
        ui.check(&format!("fixtureCalls.join('|') == 'start:{provider}'"));
        ui.until(&format!("fixtureCalls.join('|') == 'start:{provider}' && agent_login_state == 'opening' && !!$(#public-cancel)"));
        assert!(PROVIDERS.iter().all(|(selector, _)| !ui.enabled(selector)));
        assert!(ui.enabled("#public-cancel"));
        let opening_message = status_text();
        ui.check("fixtureState = 'waiting'; true");
        ui.until("agent_login_state == 'waiting'");
        ui.wait_for("waiting feedback", || status_text() != opening_message);
        ui.inside("#public-cancel", login);
        if provider != "github" {
            ui.click("#public-cancel");
            ui.until(&format!("fixtureCalls.join('|') == 'start:{provider}|cancel' && agent_login_state == 'idle' && !!$(#public-google)"));
            assert!(providers_enabled(ui));
            ui.check("fixtureCalls = []; true");
            continue;
        }
        ui.check("fixtureState = 'signed_in'; true");
        ui.until("agent_login_state == 'signed_in' && !!$(#public-logout)");
        assert!(ui.enabled("#public-logout"));
        assert!(!ui.enabled("#public-cancel"));
        assert!(PROVIDERS.iter().all(|(selector, _)| !ui.enabled(selector)));
        ui.inside("#public-logout", login);
        ui.click("#public-logout");
        ui.until("fixtureCalls.join('|') == 'start:github|logout' && agent_login_state == 'idle' && !!$(#public-google)");
        assert!(providers_enabled(ui));
        ui.check("fixtureCalls = []; true");
    }

    let mut messages = vec![idle];
    for status in [
        "timeout",
        "failed",
        "browser",
        "storage",
        "verification",
        "expired",
        "local_only",
    ] {
        let previous_message = status_text();
        ui.check(&format!("fixtureState = '{status}'; true"));
        ui.until(&format!("agent_login_state == '{status}'"));
        ui.wait_for(status, || status_text() != previous_message);
        assert!(providers_enabled(ui), "{status} must allow retry");
        assert!(!ui.enabled("#public-cancel"));
        let text = status_text();
        assert!(
            !messages.contains(&text),
            "{status} has no distinct feedback: {text}"
        );
        messages.push(text);
        ui.inside(login, ".card-connect");
        ui.text_fits("#public-status");
        if status == "verification" {
            ui.check("login(); !$(#public-login input) && !$(#public-verify) && !$(#msgbox input[name=verification_code]) && fixtureCalls.length == 0");
        }
    }

    ui.check("fixtureState = 'logout_failed'; true");
    ui.until("agent_login_state == 'logout_failed' && !!$(#public-logout)");
    assert!(ui.enabled("#public-logout"));
    ui.click("#public-logout");
    ui.until("fixtureCalls.join('|') == 'logout' && agent_login_state == 'idle'");
    ui.check("fixtureState = 'signing_out'; fixtureCalls = []; true");
    ui.until("agent_login_state == 'signing_out' && !$(#public-google)");
    assert!(!ui.enabled("#public-logout"));
    assert!(PROVIDERS.iter().all(|(selector, _)| !ui.enabled(selector)));

    ui.check("fixturePublic = false; true");
    ui.until("agent_login_state == 'private' && !using_public_server && $(#public-login).style#display == 'none'");
    for selector in PROVIDERS
        .map(|(selector, _)| selector)
        .into_iter()
        .chain(["#public-cancel", "#public-logout"])
    {
        assert!(!ui.enabled(selector), "{selector} enabled in private mode");
    }
    ui.check("!!$(li#login) && fixtureCalls.length == 0");
    ui.check("login(); true");
    ui.until("!!$(#msgbox input[name=username]) && !!$(#msgbox input[type=password])");
    ui.click("#msgbox #cancel");
    ui.check("!$(#msgbox input[name=username]) && fixtureCalls.length == 0");
    test_private_account(ui);
    ui.until("agent_login_state == 'idle' && using_public_server && !!$(#public-google)");
    assert!(providers_enabled(ui));
    ui.check("fixturePortable = false; app.update(); true");
    ui.until("!$(#public-login) && !!$(li#login)");
    ui.check("$(#remote_id).value == '123 456 789' && !!$(#connect) && !!$(#sessions-type)");
}

fn test_private_account(ui: &Ui) {
    // A previous response may complete after a new owner has signed in.
    // Exercise the real common.tis polling loop against out-of-order synthetic replies.
    ui.check("fixtureUseHttp = true; fixtureLocal['access_token'] = 'fixture-a'; getAb(); refreshCurrentUser(); fixtureRequests.length == 2");
    ui.check("reset_token(); fixtureOptions['key'] = 'fixture-b'; fixtureLocal['access_token'] = 'fixture-b'; getAb(); fixtureRequests.length == 3");
    ui.check("fixtureRequests[2].reply = JSON.stringify({data:JSON.stringify({tags:[],peers:[{id:'fixture-b'}]})}); true");
    ui.until("fixtureReplyCount == 1 && ab.peers.length == 1 && ab.peers[0].id == 'fixture-b'");
    ui.check("fixtureRequests[0].reply = JSON.stringify(fixtureBook); fixtureRequests[1].reply = JSON.stringify({error:'Invalid token'}); true");
    let until = Instant::now() + Duration::from_secs(3);
    while ui.value("fixtureReplyCount == 3").to_bool() != Some(true) {
        pump_messages();
        if Instant::now() >= until {
            panic!("Out-of-order replies: {:?}", ui.value("JSON.stringify([fixtureReplyCount,fixturePolls])"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    ui.check("fixtureLocal['access_token'] == 'fixture-b' && ab.peers.length == 1 && ab.peers[0].id == 'fixture-b' && abOwner == privateOwner()");
    ui.check("updateAb(); fixtureRequests.length == 4 && fixtureRequests[3].header == 'Authorization: Bearer fixture-b'");
    ui.check("fixtureRequests[3].reply = '{}'; fixtureOptions['key'] = 'fixture-c'; updateAb(); fixtureRequests.length == 4");
    ui.until("fixtureReplyCount == 4");
    ui.check("reset_token(); updateAb(); fixtureRequests.length == 4 && !abOwner && ab.peers.length == 0");
    ui.check("fixtureLocal['access_token'] = 'fixture-c'; getAb(); fixtureRequests[4].reply = ''; true");
    ui.until("fixtureReplyCount == 5 && !!abError && !abLoading && !abOwner");
    ui.check("updateAb(); fixtureRequests.length == 5");
    ui.check("getAb(); fixtureRequests[5].reply = JSON.stringify({status:'error'}); true");
    ui.until("fixtureReplyCount == 6 && !!abError && !abLoading && !abOwner");
    ui.check("updateAb(); fixtureRequests.length == 6");
    ui.check("reset_token(); fixtureOptions['key'] = ''; fixtureUseHttp = false; fixturePublic = true; fixtureState = 'idle'; true");
}

fn main() {
    let mut args = std::env::args().skip(1);
    sciter::set_library(&args.next().expect("sciter.dll")).unwrap();
    let baseline = args.next().as_deref() == Some("--baseline");
    sciter::set_options(sciter::RuntimeOptions::ScriptFeatures(0)).unwrap();
    for (width, height) in [(850, 500), (900, 600), (1280, 800)] {
        for dark in [false, true] {
            let theme = if dark { "dark" } else { "light" };
            println!("native public login {width}x{height} {theme}");
            let document = load_document(width, height, dark);
            let mut window = sciter::WindowBuilder::popup()
                .with_size((width, height))
                .create();
            let host = FixtureHost::default();
            window.sciter_handler(host.clone());
            assert!(window.load_html(document.as_bytes(), None));
            let ui = Ui {
                window: &window,
                host,
            };
            ui.until("!!$(.card-connect)");
            let body = ui.rect("body");
            assert!((body.right - body.left - width).abs() <= 2, "{body:?}");
            assert!((body.bottom - body.top - height).abs() <= 2, "{body:?}");
            ui.check(&format!("self.attributes.hasClass('darktheme') == {dark}"));
            test_neighbors(&ui);
            if !baseline && std::env::var_os("ACCOUNT_ONLY").is_some() {
                ui.check("fixturePublic = false; true");
                ui.until("agent_login_state == 'private'");
                test_private_account(&ui);
            } else if !baseline {
                test_personal_desktop(&ui);
                test_login(&ui);
            }
            window.dismiss();
            pump_messages();
            ui.assert_no_errors();
            println!("PASS {width}x{height} {theme}");
        }
    }
}
