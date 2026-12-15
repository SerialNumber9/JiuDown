use std::{collections::HashSet, path::PathBuf, sync::mpsc::Receiver, time::Duration};

use eframe::{App, CreationContext, Frame, NativeOptions, egui};
use egui::{
    Align, Color32, ComboBox, CornerRadius, FontId, Id, KeyboardShortcut, Layout, Margin,
    PopupCloseBehavior, RichText, ScrollArea, Stroke, Vec2, ViewportBuilder, ViewportCommand,
};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::{
    core::{self, Core, Event, TaskPatch},
    home_messages,
    model::{
        CHANNELS, FORMATS, Link, MediaBackend, ORIGINAL_MEDIA, PageManifest, PageResource, State,
        Task,
    },
    paths,
    routing::first_url,
};

const BG: Color32 = Color32::from_gray(246);
const PANEL: Color32 = Color32::from_rgb(255, 255, 255);
const INK: Color32 = Color32::from_gray(28);
const MUTED: Color32 = Color32::from_gray(94);
const LINE: Color32 = Color32::from_gray(226);
const ACCENT: Color32 = Color32::from_gray(31);
const ACCENT_SOFT: Color32 = Color32::from_gray(233);
const FOCUS: Color32 = Color32::from_rgb(47, 103, 187);
const GOOD: Color32 = Color32::from_rgb(28, 125, 83);
const BAD: Color32 = Color32::from_rgb(177, 46, 46);
const SURFACE: Color32 = Color32::from_gray(250);
const SETTINGS_CONTROL_HEIGHT: f32 = 32.0;
const PRIMARY_BUTTON_HEIGHT: f32 = 32.0;
const SIDEBAR_WIDTH: std::ops::RangeInclusive<f32> = 56.0..=212.0;
const RESOLVE_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::Enter);

const MENU_SHOW: &str = "jiudown.show";
const MENU_QUIT: &str = "jiudown.quit";
const LIST_PAGE_SIZE: usize = 50;
const LOG_PREVIEW_MAX_LINES: usize = 4;
const LOG_PREVIEW_MAX_BYTES: usize = 8192;

fn bounded_slice_len(total: usize, limit: usize) -> usize {
    total.min(limit.max(LIST_PAGE_SIZE))
}

fn next_page_limit(current: usize, total: usize) -> usize {
    current
        .max(LIST_PAGE_SIZE)
        .saturating_add(LIST_PAGE_SIZE)
        .min(total.max(LIST_PAGE_SIZE))
}

fn prepend_log_preview(existing: &str, line: &str, max_lines: usize, max_bytes: usize) -> String {
    if max_lines == 0 || max_bytes == 0 {
        return String::new();
    }
    let mut out = String::new();
    for entry in std::iter::once(line).chain(existing.lines()).take(max_lines) {
        let sep = usize::from(!out.is_empty());
        if out.len() + sep + entry.len() > max_bytes {
            if out.is_empty() {
                let mut end = max_bytes.min(entry.len());
                while end > 0 && !entry.is_char_boundary(end) {
                    end -= 1;
                }
                out.push_str(&entry[..end]);
            }
            break;
        }
        if sep > 0 {
            out.push('\n');
        }
        out.push_str(entry);
    }
    out
}

#[cfg(windows)]
fn trim_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(not(windows))]
fn trim_working_set() {}

pub fn run() -> eframe::Result {
    let icon = load_icon();
    let viewport = ViewportBuilder::default()
        .with_title("JiuDown")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([700.0, 510.0]);
    let options = NativeOptions {
        viewport: match icon.clone() {
            Some(icon) => viewport.with_icon(icon),
            None => viewport,
        },
        ..Default::default()
    };
    eframe::run_native(
        "JiuDown",
        options,
        Box::new(move |context| {
            style(context);
            context
                .egui_ctx
                .send_viewport_cmd(ViewportCommand::SetTheme(egui::SystemTheme::Light));
            #[cfg(windows)]
            style_title_bar(context);
            Ok(Box::new(Application::new(context, icon)))
        }),
    )
}

#[cfg(windows)]
fn style_title_bar(context: &CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::{COLORREF, HWND},
        Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute},
    };

    let Ok(handle) = context.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let window = HWND(handle.hwnd.get() as *mut _);
    let color_ref =
        |color: Color32| COLORREF(u32::from_le_bytes([color.r(), color.g(), color.b(), 0]));
    for (attribute, color) in [(DWMWA_CAPTION_COLOR, BG), (DWMWA_TEXT_COLOR, INK)] {
        let color = color_ref(color);
        unsafe {
            let _ = DwmSetWindowAttribute(
                window,
                attribute,
                (&raw const color).cast(),
                size_of::<COLORREF>() as u32,
            );
        }
    }
}

struct Application {
    core: Core,
    default_browser: Option<&'static crate::browser_choice::Browser>,
    retry_after_settings: Option<String>,
    events: Receiver<Event>,
    input: String,
    links: Vec<Link>,
    tasks: Vec<Task>,
    records: Vec<String>,
    log_preview: String,
    page: Page,
    sidebar_collapsed: bool,
    home_message: String,
    focus_input: bool,
    installing: bool,
    install_error: String,
    hidden: bool,
    notice: String,
    tray: Option<Tray>,
    force_quit: bool,
    visible_links_limit: usize,
    visible_tasks_limit: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Download,
    Tasks,
    Settings,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Download => "新建下载",
            Self::Tasks => "下载任务",
            Self::Settings => "设置",
        }
    }
}

#[derive(Clone, Copy)]
enum Glyph {
    Sidebar,
    Compose,
    Queue,
    Settings,
}

struct Tray {
    _icon: TrayIcon,
    show: MenuItem,
    quit: MenuItem,
}

fn queue_ready(links: &mut Vec<Link>, tasks: &mut Vec<Task>, id: Option<&str>) {
    let ready = links.extract_if(.., |link| link.ready() && id.is_none_or(|id| id == link.id));
    tasks.extend(ready.map(Task::new));
}

fn resource_badge(ui: &mut egui::Ui, resource: &PageResource) {
    egui::Frame::new()
        .fill(ACCENT_SOFT)
        .corner_radius(4.0)
        .inner_margin(Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(
                RichText::new(resource.category().label())
                    .size(12.0)
                    .color(MUTED),
            )
        });
}

fn resource_list(ui: &mut egui::Ui, group: &str, resources: &mut [PageResource]) {
    ui.push_id(group, |ui| {
        let all = resources.iter().all(|item| item.selected);
        ui.horizontal(|ui| {
            if group == "主要内容" {
                ui.label(RichText::new(format!("主要内容 · {} 项", resources.len())).color(INK));
            }
            if ui
                .add(small_button(if all { "取消全选" } else { "全选" }))
                .clicked()
            {
                for item in resources.iter_mut() {
                    item.selected = !all;
                }
            }
        });
        ScrollArea::vertical()
            .id_salt("rows")
            .max_height(208.0)
            .auto_shrink([false, true])
            .show_rows(ui, 28.0, resources.len(), |ui, rows| {
                for resource in &mut resources[rows] {
                    ui.push_id(egui::IdSalt::new(&resource.url), |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                let check = ui.checkbox(&mut resource.selected, "");
                                resource_badge(ui, resource);
                                let label = ui
                                    .add(egui::Label::new(&resource.name).truncate())
                                    .on_hover_text(&resource.url);
                                check.labelled_by(label.id);
                            },
                        );
                    });
                }
            });
    });
}

enum ResourceAction {
    None,
    AddSelected(Vec<PageResource>),
    DownloadAll(Vec<PageResource>),
}

fn resource_picker(ui: &mut egui::Ui, manifest: &mut PageManifest) -> ResourceAction {
    let mut action = ResourceAction::None;
    let (primary, secondary) = manifest.resources.split_at_mut(manifest.primary_count);
    if !primary.is_empty() {
        resource_list(ui, "主要内容", primary);
    }
    if !secondary.is_empty() {
        egui::CollapsingHeader::new(format!("其他资源 · {} 项", secondary.len()))
            .id_salt("secondary-resources")
            .default_open(false)
            .show(ui, |ui| resource_list(ui, "其他资源", secondary));
    }
    ui.add_space(10.0);
    if manifest.truncated {
        ui.label(RichText::new("仅展示前 500 项资源").size(12.0).color(MUTED));
    }
    let total = manifest.resources.len();
    let selected = manifest
        .resources
        .iter()
        .filter(|resource| resource.selected)
        .count();
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("已选 {selected} 项")).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(total > 0, primary_button("一键全部下载"))
                .clicked()
            {
                for resource in &mut manifest.resources {
                    resource.selected = true;
                }
                action = ResourceAction::DownloadAll(manifest.take_selected());
            }
            if ui
                .add_enabled(selected > 0, small_button("添加所选"))
                .clicked()
            {
                action = ResourceAction::AddSelected(manifest.take_selected());
            }
        });
    });
    action
}

impl Application {
    fn new(context: &CreationContext<'_>, icon: Option<egui::IconData>) -> Self {
        let (sender, events) = core::events();
        let config = core::load_config();
        let core = Core::new(sender, config);
        let records = load_records(&core.root());
        let log_preview = read_log_tail(&paths::logs().join("app.log"), 4, 8192);
        let tray = icon.and_then(|icon| Tray::new(icon).ok());
        core::log(&core.root(), "启动");
        context.egui_ctx.set_theme(egui::Theme::Light);
        Self {
            core,
            default_browser: None,
            retry_after_settings: None,
            events,
            input: String::new(),
            links: Vec::new(),
            tasks: Vec::new(),
            records,
            log_preview,
            page: Page::Download,
            sidebar_collapsed: false,
            home_message: home_messages::pick(&paths::data()),
            focus_input: false,
            installing: false,
            install_error: String::new(),
            hidden: false,
            notice: String::new(),
            tray,
            force_quit: false,
            visible_links_limit: LIST_PAGE_SIZE,
            visible_tasks_limit: LIST_PAGE_SIZE,
        }
    }

    fn links_from_input(&mut self) {
        let default_format = FORMATS
            .iter()
            .position(|format| *format == self.core.config.default_format)
            .unwrap_or(0);
        let mut seen = HashSet::new();
        let mut fresh = Vec::new();
        for line in self.input.lines() {
            let Some(url) = first_url(line) else {
                continue;
            };
            if !seen.insert(url.clone()) {
                continue;
            }
            fresh.push(Link::new(url, default_format));
        }
        self.links
            .retain(|link| link.torrent() || link.page_resource.is_some());
        fresh.retain(|link| !self.links.iter().any(|existing| existing.url == link.url));
        for link in &fresh {
            self.core.resolve(link);
        }
        self.links.extend(fresh);
        self.input.clear();
        if self.links.is_empty() {
            self.notice = "没有可用链接".to_owned();
            return;
        }
        self.notice = format!("{} 条链接", self.links.len());
    }

    fn import_torrents(&mut self, files: Vec<PathBuf>) {
        let mut count = 0;
        for path in files {
            if self
                .links
                .iter()
                .any(|link| link.torrent_file.as_ref() == Some(&path))
            {
                continue;
            }
            let mut link = Link::new(String::new(), 0);
            link.torrent_file = Some(path);
            self.core.resolve(&link);
            self.links.push(link);
            count += 1;
        }
        self.notice = if count > 0 {
            format!("已导入 {count} 个种子文件")
        } else {
            "这些种子已经导入".to_owned()
        };
    }

    fn poll(&mut self, context: &egui::Context) {
        while let Ok(event) = self.events.try_recv() {
            context.request_repaint();
            match event {
                Event::FileResolved(id, resource, signature) => {
                    self.file_resolved(id, resource, signature)
                }
                Event::PageResolved(id, result) => self.page_resolved(id, result),
                Event::TorrentResolved(id, result) => self.torrent_resolved(id, result),
                Event::Resolved(id, result) => self.resolve_result(id, result),
                Event::Progress(id, patch) => self.apply_patch(id, patch),
                Event::Installed(result) => {
                    self.installing = false;
                    match result {
                        Ok(()) => {
                            self.install_error.clear();
                            self.notice = "下载核心 可用".to_owned();
                            core::log(&self.core.root(), "下载核心安装完成");
                            for link in self.links.iter_mut().filter(|link| {
                                !link.torrent()
                                    && !link.direct_resource()
                                    && !link.resolved
                                    && !link.busy
                            }) {
                                link.busy = true;
                                link.error.clear();
                                self.core.resolve(link);
                            }
                        }
                        Err(error) => {
                            self.install_error = error.clone();
                            core::log(&self.core.root(), &format!("下载核心安装失败：{error}"));
                            self.notice = error;
                        }
                    }
                }
            }
        }
        self.schedule();
        self.tray_events(context);
    }

    fn page_resolved(&mut self, id: String, result: Result<crate::model::PageManifest, String>) {
        let Some(link) = self.links.iter_mut().find(|link| link.id == id) else {
            return;
        };
        link.busy = false;
        match result {
            Ok(mut manifest) => {
                manifest.prepare_choices();
                link.title = manifest.title.clone();
                link.resolved = true;
                link.error.clear();
                self.notice = format!("找到 {} 项网页资源，请选择后添加", manifest.resources.len());
                link.page_manifest = Some(manifest);
            }
            Err(error) => {
                link.resolved = false;
                link.error = error;
            }
        }
    }

    fn file_resolved(
        &mut self,
        id: String,
        resource: crate::model::PageResource,
        signature: Option<crate::resource_format::FileSignature>,
    ) {
        let Some(link) = self.links.iter_mut().find(|link| link.id == id) else {
            return;
        };
        self.notice = format!("可下载原始文件 · {}", resource.name);
        link.title = resource.name.clone();
        link.page_resource = Some(resource);
        link.detected_file = signature;
        link.busy = false;
        link.resolved = true;
        link.error.clear();
    }

    fn torrent_resolved(
        &mut self,
        id: String,
        result: Result<(String, crate::model::TorrentManifest), String>,
    ) {
        let Some(link) = self.links.iter_mut().find(|link| link.id == id) else {
            return;
        };
        link.busy = false;
        match result {
            Ok((title, manifest)) => {
                if link.torrent_file.is_none() && !link.magnet() {
                    link.torrent_file = Some(
                        paths::data()
                            .join("web-torrents")
                            .join(format!("{}.torrent", link.id)),
                    );
                }
                link.title = title;
                link.error.clear();
                link.resolved = true;
                if link
                    .torrent_manifest
                    .as_ref()
                    .is_none_or(|previous| previous.hash != manifest.hash)
                {
                    link.torrent_manifest = Some(manifest);
                }
                self.notice = "已获取种子文件清单，请勾选后下载".to_owned();
            }
            Err(error) => {
                link.resolved = false;
                link.error = error;
            }
        }
    }

    fn resolve_result(&mut self, id: String, result: Result<core::Resolved, String>) {
        let Some(link) = self.links.iter_mut().find(|link| link.id == id) else {
            return;
        };
        link.busy = false;
        match result {
            Ok(resolved) => {
                link.title = resolved.title;
                link.levels = resolved.levels;
                link.images = resolved.images;
                link.media_backend = resolved.media_backend;
                if matches!(link.media_backend, MediaBackend::DirectAudio(_)) && !link.audio() {
                    link.format_index = ORIGINAL_MEDIA;
                }
                if let MediaBackend::DirectMatroska(source) = link.media_backend
                    && (link.format_index == 0 || (link.audio() && source.audio.is_none()))
                {
                    link.format_index = ORIGINAL_MEDIA;
                }
                link.quality_index =
                    preferred_quality(&link.levels, &self.core.config.default_quality);
                link.error.clear();
                link.resolved = true;
                self.notice = format!("{} · {} 个档位", link.title, link.levels.len());
                core::log(&self.core.root(), &format!("解析成功：{}", link.url));
            }
            Err(error) => {
                link.resolved = false;
                link.error = error.clone();
                self.notice = error.clone();
                core::log(&self.core.root(), &format!("解析失败：{error}"));
            }
        }
    }

    fn apply_patch(&mut self, id: String, patch: TaskPatch) {
        let became_done = patch.state == Some(State::Done);
        let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) else {
            return;
        };
        if task.state == State::Paused {
            return;
        }
        if let Some(title) = patch.title {
            task.link.title = title;
        }
        if let Some(state) = patch.state {
            task.state = state;
            if state == State::Done {
                let record = format!(
                    "{} · {} · {}",
                    task.link.title,
                    task.link.format(),
                    task.link.quality()
                );
                self.records.push(record);
                save_records(&self.core.root(), &self.records);
                self.log_preview = prepend_log_preview(
                    &self.log_preview,
                    &format!("完成：{}", task.link.title),
                    LOG_PREVIEW_MAX_LINES,
                    LOG_PREVIEW_MAX_BYTES,
                );
                core::log(&self.core.root(), &format!("完成：{}", task.link.title));
            }
            if state == State::Failed {
                self.log_preview = prepend_log_preview(
                    &self.log_preview,
                    &format!("失败：{}", task.link.title),
                    LOG_PREVIEW_MAX_LINES,
                    LOG_PREVIEW_MAX_BYTES,
                );
                core::log(&self.core.root(), &format!("失败：{}", task.link.title));
            }
        }
        if let Some(progress) = patch.progress {
            task.progress = progress;
        }
        if let Some(speed) = patch.speed {
            task.speed = speed;
        }
        if let Some(size) = patch.size {
            task.size = size;
        }
        if let Some(error) = patch.error {
            task.error = error;
        }
        if let Some(output) = patch.output {
            task.output = output;
        }
        if became_done && self.core.config.open_folder_when_done && self.active_tasks() == 0 {
            let _ = open::that(&self.core.config.download_dir);
        }
    }

    fn schedule(&mut self) {
        let max = self.core.config.max_tasks.max(1);
        let mut active = self
            .tasks
            .iter()
            .filter(|task| task.started && matches!(task.state, State::Queued | State::Working))
            .count();
        for index in 0..self.tasks.len() {
            if active >= max {
                break;
            }
            let task = self.tasks[index].clone();
            if task.started || task.state != State::Queued {
                continue;
            }
            self.tasks[index].started = true;
            self.core.start(&task);
            active += 1;
        }
    }

    fn tray_events(&mut self, context: &egui::Context) {
        let Some(tray) = &self.tray else { return };
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == tray.show.id() {
                self.hidden = false;
                context.send_viewport_cmd(ViewportCommand::Visible(true));
                context.send_viewport_cmd(ViewportCommand::Focus);
            } else if event.id == tray.quit.id() {
                self.force_quit = true;
                context.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn enqueue(&mut self, id: Option<&str>) {
        let start = self.tasks.len();
        queue_ready(&mut self.links, &mut self.tasks, id);
        let added = &self.tasks[start..];
        for task in added.iter().filter(|t| !t.link.torrent()) {
            core::log(&self.core.root(), &format!("加入队列：{}", task.link.url));
        }
        self.notice = match added {
            [] => "没有可下载链接".to_owned(),
            [task] => format!("已加入：{}", task.link.title),
            tasks => format!("已加入 {} 项", tasks.len()),
        };
    }

    fn retry(&mut self, id: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            task.state = State::Queued;
            task.error.clear();
            task.progress = 0.0;
            task.speed.clear();
            task.size.clear();
            task.output.clear();
            task.started = false;
        }
    }

    fn open_output(&self, task: &Task) {
        let path = if task.output.is_empty() {
            PathBuf::from(&self.core.config.download_dir)
        } else {
            PathBuf::from(&task.output)
        };
        let target = if path.is_file() {
            path.parent().unwrap_or(&path).to_path_buf()
        } else {
            path
        };
        let _ = open::that(target);
    }

    fn is_en(&self) -> bool {
        self.core.config.english()
    }

    fn tr(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.is_en() { en } else { zh }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, expansion: f32, narrow: bool) {
        let opacity = egui::remap_clamp(expansion, 0.38..=0.82, 0.0..=1.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), 34.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                let label = if self.sidebar_collapsed {
                    "展开侧栏"
                } else {
                    "折叠侧栏"
                };
                let response = ui
                    .add_enabled_ui(!narrow, |ui| icon_button(ui, Glyph::Sidebar, label))
                    .inner;
                if response.clicked() {
                    self.sidebar_collapsed = !self.sidebar_collapsed;
                    ui.ctx().request_repaint();
                }
                if opacity > 0.0 {
                    let title_area = ui.available_rect_before_wrap();
                    ui.painter().with_clip_rect(title_area).text(
                        egui::pos2(title_area.left(), response.rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        "JiuDown",
                        FontId::proportional(17.0),
                        INK.gamma_multiply(opacity),
                    );
                }
            },
        );
        ui.add_space(18.0);

        if nav_row(
            ui,
            Glyph::Compose,
            self.tr("新建下载", "New Download"),
            self.page == Page::Download,
            expansion,
            None,
        )
        .clicked()
        {
            self.page = Page::Download;
            self.focus_input = true;
        }
        let active = self.active_tasks();
        if nav_row(
            ui,
            Glyph::Queue,
            self.tr("下载任务", "Tasks"),
            self.page == Page::Tasks,
            expansion,
            (active != 0).then_some(active),
        )
        .clicked()
        {
            self.page = Page::Tasks;
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if nav_row(
                ui,
                Glyph::Settings,
                self.tr("设置", "Settings"),
                self.page == Page::Settings,
                expansion,
                None,
            )
            .clicked()
            {
                self.open_settings(None);
            }
        });
    }

    fn open_settings(&mut self, retry_id: Option<String>) {
        self.retry_after_settings = retry_id;
        self.page = Page::Settings;
        if self.core.config.detect_default_browser {
            self.default_browser = crate::browser_choice::system_default();
        }
    }

    fn reparse(&mut self, id: &str) {
        if let Some(link) = self
            .links
            .iter_mut()
            .find(|link| link.id == id && !link.busy)
        {
            link.page_manifest = None;
            link.busy = true;
            link.error.clear();
            self.core.resolve(link);
        }
    }

    fn active_tasks(&self) -> usize {
        self.tasks
            .iter()
            .filter(|task| matches!(task.state, State::Queued | State::Working))
            .count()
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let available = self.core.core_available();
        egui::Frame::new()
            .fill(PANEL)
            .inner_margin(Margin::symmetric(22, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.page.title()).strong().color(INK));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let status = if self.installing {
                            "正在安装下载核心"
                        } else if available {
                            "下载核心可用"
                        } else {
                            "下载核心不可用"
                        };
                        if !available && !self.installing && ui.add(small_button("安装")).clicked()
                        {
                            self.installing = true;
                            self.install_error.clear();
                            self.core.install();
                        }
                        ui.label(RichText::new(status).size(12.0).color(MUTED));
                        if self.installing {
                            ui.add(egui::Spinner::new().size(12.0));
                        } else {
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
                            ui.painter().circle_filled(
                                rect.center(),
                                3.0,
                                if available { GOOD } else { BAD },
                            );
                        }
                    });
                });
            });
        ui.separator();
    }

    fn download_panel(&mut self, ui: &mut egui::Ui, height: f32) {
        if self.links.is_empty() {
            ui.add_space((height * 0.15).clamp(8.0, 110.0));
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 11, BG);
                paint_glyph(ui.painter(), rect.center(), Glyph::Compose, INK);
                ui.add_space(5.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&self.home_message)
                            .size(29.0)
                            .strong()
                            .color(INK),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.label(
                    RichText::new("粘贴链接。视频可选清晰度和文件类型，磁力链下载原始文件。")
                        .color(MUTED.gamma_multiply(0.75)),
                );
            });
            ui.add_space(18.0);
        }

        self.input_panel(ui);
        if !self.notice.is_empty() {
            ui.add(
                egui::Label::new(RichText::new(&self.notice).size(12.0).color(MUTED)).truncate(),
            )
            .on_hover_text(&self.notice);
        }
    }

    fn input_panel(&mut self, ui: &mut egui::Ui) {
        let urls = self
            .input
            .lines()
            .filter_map(first_url)
            .collect::<HashSet<_>>();
        let link_count = urls.len();
        let enabled = link_count > 0;
        let input_id = Id::unique("link-composer");
        let shortcut = enabled
            && ui.memory(|memory| memory.has_focus(input_id))
            && ui.input_mut(|input| input.consume_shortcut(&RESOLVE_SHORTCUT));
        let mut submit = false;
        let dragging_torrent = ui.input(|input| {
            input
                .raw
                .hovered_files
                .iter()
                .any(|file| file.path.as_deref().is_some_and(is_torrent_file))
        });
        frame(
            ui,
            if dragging_torrent { ACCENT_SOFT } else { PANEL },
            |ui| {
                let input = ScrollArea::vertical()
                    .max_height(106.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.input)
                                .id(input_id)
                                .hint_text(if dragging_torrent {
                                    "松开以读取种子文件"
                                } else {
                                    "粘贴链接，或拖入 .torrent 文件"
                                })
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .frame(egui::Frame::NONE),
                        )
                    })
                    .inner;
                if std::mem::take(&mut self.focus_input) {
                    input.request_focus();
                }
                ui.add_space(5.0);
                let footer = ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), PRIMARY_BUTTON_HEIGHT),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let detail = if link_count == 0 {
                            "每行一个链接".to_owned()
                        } else {
                            format!("{link_count} 条链接")
                        };
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            submit = ui
                                .add_enabled(enabled, primary_button("获取"))
                                .on_hover_text(if enabled {
                                    "Ctrl + Enter"
                                } else {
                                    "请先输入有效链接"
                                })
                                .clicked();
                        });
                        detail
                    },
                );
                ui.painter().text(
                    egui::pos2(
                        footer.response.rect.left(),
                        footer.response.rect.bottom() + 1.0,
                    ),
                    egui::Align2::LEFT_BOTTOM,
                    footer.inner,
                    FontId::proportional(12.0),
                    MUTED,
                );
            },
        );
        if submit || shortcut {
            self.links_from_input();
        }
    }

    fn links_panel(&mut self, ui: &mut egui::Ui) {
        let ready = self.links.iter().filter(|link| link.ready()).count();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{ready} / {} 条可下载", self.links.len()))
                    .size(13.0)
                    .color(MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(ready > 0, small_button("全部下载"))
                    .clicked()
                {
                    self.enqueue(None);
                }
            });
        });
        ui.separator();
        if self.links.len() <= LIST_PAGE_SIZE {
            self.visible_links_limit = LIST_PAGE_SIZE;
        }
        let visible = bounded_slice_len(self.links.len(), self.visible_links_limit);
        let ids = self
            .links
            .iter()
            .take(visible)
            .map(|link| link.id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            ui.push_id(&id, |ui| self.link_row(ui, &id));
        }
        if visible < self.links.len() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("已显示 {visible} / {} 条链接", self.links.len()))
                        .size(12.0)
                        .color(MUTED),
                );
                if ui.add(small_button("加载更多")).clicked() {
                    self.visible_links_limit =
                        next_page_limit(self.visible_links_limit, self.links.len());
                }
            });
        }
    }

    fn link_row(&mut self, ui: &mut egui::Ui, id: &str) {
        let Some(index) = self.links.iter().position(|link| link.id == id) else {
            return;
        };
        let link = &self.links[index];
        let enter =
            ui.ctx()
                .animate_bool_with_time(Id::unique(("link-enter", &link.id)), true, 0.18);
        frame(ui, SURFACE, |ui| {
            let link = &self.links[index];
            let mut remove = false;
            let mut refresh = false;
            ui.set_opacity(enter);
            ui.horizontal(|ui| {
                if link.busy {
                    ui.spinner();
                } else if link.ready() || link.page_manifest.is_some() {
                    ui.label(RichText::new("●").size(10.0).color(GOOD));
                } else {
                    ui.label(RichText::new("●").size(10.0).color(BAD));
                }
                let source = link.source();
                let title = if link.title.is_empty() {
                    &source
                } else {
                    &link.title
                };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(small_button("移除")).clicked() {
                        remove = true;
                    } else if ui
                        .add_enabled(!link.busy, small_button("重新解析"))
                        .clicked()
                    {
                        refresh = true;
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if let Some(resource) = &link.page_resource {
                            resource_badge(ui, resource);
                        }
                        ui.add(
                            egui::Label::new(RichText::new(title).strong().color(INK)).truncate(),
                        )
                        .on_hover_text(format!("{title}\n{source}"));
                    });
                });
            });
            if remove {
                self.links.remove(index);
                return;
            }
            if refresh {
                self.reparse(id);
                return;
            }
            if link.busy {
                ui.label(
                    RichText::new(if link.torrent() {
                        "正在读取种子…"
                    } else {
                        "正在解析链接…"
                    })
                    .size(12.0)
                    .color(MUTED),
                );
                return;
            }
            if !link.error.is_empty() {
                ui.add(egui::Label::new(RichText::new(&link.error).size(12.0).color(BAD)).wrap());
                if url::Url::parse(&link.url)
                    .is_ok_and(|url| crate::routing::selected_x_video(&url))
                {
                    let change = ui
                        .horizontal(|ui| {
                            let change = ui.add(small_button("更换登录浏览器")).clicked();
                            ui.hyperlink_to("在默认浏览器打开原帖", &link.url);
                            change
                        })
                        .inner;
                    if change {
                        self.open_settings(Some(id.to_owned()));
                    }
                }
                return;
            }
            ui.add_space(10.0);
            if link.page_manifest.is_some() {
                self.page_resources(ui, index);
                return;
            }
            if link.torrent() {
                self.torrent_files(ui, index);
                return;
            }
            let link = self.links[index].clone();
            ui.horizontal(|ui| {
                ui.add_enabled_ui(link.ready(), |ui| {
                    if link.direct_resource() {
                        ui.label(RichText::new("原始文件").color(INK));
                    } else if link.gallery() {
                        ui.label(RichText::new("图集").color(INK));
                    } else {
                        ComboBox::from_id_salt(("format", &link.id))
                            .width(92.0)
                            .selected_text(if link.original_audio() {
                                "原始音频"
                            } else if link.original_video() {
                                "原始视频"
                            } else {
                                link.format()
                            })
                            .close_behavior(PopupCloseBehavior::CloseOnClick)
                            .show_ui(ui, |ui| {
                                if let MediaBackend::DirectAudio(source) = link.media_backend
                                    && ui
                                        .selectable_label(
                                            link.original_audio(),
                                            format!("原始音频 · {}", source.kind.extension()),
                                        )
                                        .clicked()
                                {
                                    self.links[index].format_index = ORIGINAL_MEDIA;
                                }
                                if let MediaBackend::DirectMatroska(source) = link.media_backend
                                    && ui
                                        .selectable_label(
                                            link.original_video(),
                                            format!("原始视频 · {}", source.container.extension()),
                                        )
                                        .clicked()
                                {
                                    self.links[index].format_index = ORIGINAL_MEDIA;
                                }
                                for (format_index, format) in FORMATS.iter().enumerate() {
                                    if matches!(link.media_backend, MediaBackend::DirectMatroska(source) if source.audio.is_none())
                                        && matches!(*format, "mp3" | "wav")
                                    {
                                        continue;
                                    }
                                    if ui
                                        .selectable_label(
                                            link.format_index == format_index,
                                            *format,
                                        )
                                        .clicked()
                                    {
                                        self.links[index].format_index = format_index;
                                    }
                                }
                            });
                        if link.audio() {
                            ComboBox::from_id_salt(("channel", &link.id))
                                .width(118.0)
                                .selected_text(CHANNELS[link.channel_index])
                                .close_behavior(PopupCloseBehavior::CloseOnClick)
                                .show_ui(ui, |ui| {
                                    for (channel_index, channel) in CHANNELS.iter().enumerate() {
                                        if ui
                                            .selectable_label(
                                                link.channel_index == channel_index,
                                                *channel,
                                            )
                                            .clicked()
                                        {
                                            self.links[index].channel_index = channel_index;
                                        }
                                    }
                                });
                        } else if matches!(link.media_backend, MediaBackend::DirectAudio(_)) {
                            ui.label(RichText::new(link.quality()).color(MUTED));
                        } else {
                            let levels = link.levels.clone();
                            ComboBox::from_id_salt(("quality", &link.id))
                                .width(128.0)
                                .selected_text(link.quality())
                                .close_behavior(PopupCloseBehavior::CloseOnClick)
                                .show_ui(ui, |ui| {
                                    for (quality_index, level) in levels.iter().enumerate() {
                                        if ui
                                            .selectable_label(
                                                link.quality_index == quality_index,
                                                &level.label,
                                            )
                                            .clicked()
                                        {
                                            self.links[index].quality_index = quality_index;
                                        }
                                    }
                                });
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let download = ui.add(primary_button("下载"));
                        if download.clicked() {
                            self.enqueue(Some(&link.id));
                        }
                    });
                });
            });
        });
        ui.add_space(8.0);
    }

    fn page_resources(&mut self, ui: &mut egui::Ui, index: usize) {
        let link = &mut self.links[index];
        let Some(manifest) = link.page_manifest.as_mut() else {
            return;
        };
        let action = ui
            .push_id(&link.id, |ui| resource_picker(ui, manifest))
            .inner;
        let (items, download_now) = match action {
            ResourceAction::None => return,
            ResourceAction::AddSelected(items) => (items, false),
            ResourceAction::DownloadAll(items) => (items, true),
        };
        if items.is_empty() {
            return;
        }
        let folder = manifest.folder.clone();
        if manifest.resources.is_empty() {
            self.links.remove(index);
        }
        if download_now {
            let mut queued = 0usize;
            let mut resolving = 0usize;
            for resource in items {
                if self.tasks.iter().any(|task| task.link.url == resource.url) {
                    continue;
                }
                let is_direct_mp4 = resource.kind == "video"
                    && url::Url::parse(&resource.url)
                        .is_ok_and(|u| crate::routing::suffix(&u).as_deref() == Some("mp4"));
                let is_direct_file = matches!(resource.kind.as_str(), "image" | "file");
                if is_direct_file || is_direct_mp4 {
                    let mut link = Link::new(resource.url.clone(), 0);
                    link.title = resource.name.clone();
                    link.folder = folder.clone();
                    link.busy = false;
                    link.resolved = true;
                    if is_direct_mp4 {
                        link.media_backend = MediaBackend::DirectMp4;
                        link.levels = vec![crate::model::Level {
                            label: "原始".to_owned(),
                            selector: String::new(),
                            height: 0,
                        }];
                    }
                    link.page_resource = Some(resource);
                    core::log(&self.core.root(), &format!("加入队列：{}", link.url));
                    self.tasks.push(Task::new(link));
                    queued += 1;
                } else {
                    if self
                        .links
                        .iter()
                        .any(|link| link.url == resource.url && link.page_manifest.is_none())
                    {
                        continue;
                    }
                    let mut link = Link::new(
                        resource.url.clone(),
                        if resource.kind == "audio" { 2 } else { 0 },
                    );
                    link.folder = folder.clone();
                    if resource.kind != "magnet" {
                        link.page_resource = Some(resource);
                    }
                    self.core.resolve(&link);
                    self.links.push(link);
                    resolving += 1;
                }
            }
            self.notice = match (queued, resolving) {
                (0, 0) => "资源已在下载队列中".to_owned(),
                (q, 0) => format!("已一键加入 {q} 项到下载队列"),
                (0, r) => format!("已添加 {r} 项资源等待解析"),
                (q, r) => format!("已一键加入 {q} 项下载，另有 {r} 项解析中"),
            };
            return;
        }
        let start = self.links.len();
        for resource in items {
            if self
                .links
                .iter()
                .any(|link| link.url == resource.url && link.page_manifest.is_none())
            {
                continue;
            }
            let mut link = Link::new(
                resource.url.clone(),
                if resource.kind == "audio" { 2 } else { 0 },
            );
            link.folder = folder.clone();
            if resource.kind != "magnet" {
                link.page_resource = Some(resource);
            }
            self.core.resolve(&link);
            self.links.push(link);
        }
        self.notice = match self.links.len() - start {
            0 => "所选资源已在待下载列表中".to_owned(),
            count => format!("已添加 {count} 项资源"),
        };
    }

    fn torrent_files(&mut self, ui: &mut egui::Ui, index: usize) {
        let link = &mut self.links[index];
        let Some(manifest) = link.torrent_manifest.as_mut() else {
            return;
        };
        ui.push_id(&link.id, |ui| {
            let files = &mut manifest.files;
            let all_selected = files.iter().all(|file| file.selected);
            ui.horizontal(|ui| {
                if ui
                    .add(small_button(if all_selected {
                        "取消全选"
                    } else {
                        "全选"
                    }))
                    .clicked()
                {
                    for file in files.iter_mut() {
                        file.selected = !all_selected;
                    }
                }
                ui.label(RichText::new(format!("{} 个文件", files.len())).color(MUTED));
            });
            let row_height = 26.0;
            ScrollArea::vertical()
                .id_salt("torrent-files")
                .max_height(208.0)
                .auto_shrink([false, true])
                .show_rows(ui, row_height, files.len(), |ui, rows| {
                    for row in rows {
                        let file = &mut files[row];
                        ui.push_id(file.index, |ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), row_height),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    let check = ui.checkbox(&mut file.selected, "");
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(file_size(file.size))
                                                .size(12.0)
                                                .color(MUTED),
                                        );
                                        ui.with_layout(
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                let label = ui
                                                    .add(egui::Label::new(&file.path).truncate())
                                                    .on_hover_text(&file.path);
                                                check.labelled_by(label.id);
                                            },
                                        );
                                    });
                                },
                            );
                        });
                    }
                });
        });
        let (count, size) = manifest
            .files
            .iter()
            .filter(|file| file.selected)
            .fold((0, 0u64), |(count, sum), file| {
                (count + 1, sum.saturating_add(file.size))
            });
        let id = link.id.clone();
        ui.separator();
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), PRIMARY_BUTTON_HEIGHT),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.label(
                    RichText::new(format!("已选 {count} 个 · {}", file_size(size))).color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(count > 0, primary_button("下载")).clicked() {
                        self.enqueue(Some(&id));
                    }
                });
            },
        );
    }

    fn tasks_panel(&mut self, ui: &mut egui::Ui) {
        heading(
            ui,
            "下载任务",
            "查看进度、重试失败任务，或打开已下载的文件。",
        );
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} 项进行中 · {} 项任务",
                    self.active_tasks(),
                    self.tasks.len()
                ))
                .size(13.0)
                .color(MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let has_completed = self.tasks.iter().any(|task| task.state == State::Done);
                if ui
                    .add_enabled(has_completed, small_button("清空已完成"))
                    .clicked()
                {
                    self.tasks.retain(|task| task.state != State::Done);
                }
            });
        });
        ui.separator();
        if self.tasks.is_empty() {
            ui.add_space(36.0);
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new("暂无下载任务").size(18.0).strong().color(INK));
                ui.add_space(8.0);
                ui.label(RichText::new("添加下载后，可在这里查看进度。").color(MUTED));
                ui.add_space(14.0);
                if ui
                    .add(small_button("新建下载").min_size(Vec2::new(0.0, PRIMARY_BUTTON_HEIGHT)))
                    .clicked()
                {
                    self.page = Page::Download;
                    self.focus_input = true;
                }
            });
            return;
        }
        if self.tasks.len() <= LIST_PAGE_SIZE {
            self.visible_tasks_limit = LIST_PAGE_SIZE;
        }
        let visible = bounded_slice_len(self.tasks.len(), self.visible_tasks_limit);
        let ids = self
            .tasks
            .iter()
            .take(visible)
            .map(|task| task.id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            self.task_row(ui, &id);
        }
        if visible < self.tasks.len() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("已显示 {visible} / {} 项任务", self.tasks.len()))
                        .size(12.0)
                        .color(MUTED),
                );
                if ui.add(small_button("加载更多")).clicked() {
                    self.visible_tasks_limit =
                        next_page_limit(self.visible_tasks_limit, self.tasks.len());
                }
            });
        }
    }

    fn task_row(&mut self, ui: &mut egui::Ui, id: &str) {
        let Some(index) = self.tasks.iter().position(|task| task.id == id) else {
            return;
        };
        let task = self.tasks[index].clone();
        let color = state_color(task.state);
        frame(ui, SURFACE, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(task.state.label())
                        .size(12.0)
                        .strong()
                        .color(color),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if task.state != State::Working && ui.add(small_button("移除")).clicked() {
                        self.tasks.remove(index);
                    }
                    if matches!(task.state, State::Queued | State::Working)
                        && ui.add(small_button("暂停")).clicked()
                        && let Some(item) = self.tasks.get_mut(index)
                    {
                        item.state = State::Paused;
                        item.started = false;
                        item.speed.clear();
                    }
                    if task.state == State::Paused
                        && ui.add(small_button("继续")).clicked()
                        && let Some(item) = self.tasks.get_mut(index)
                    {
                        item.state = State::Queued;
                        item.started = false;
                    }
                    if task.state == State::Failed && ui.add(small_button("重试")).clicked() {
                        self.retry(id);
                    }
                    if task.state != State::Queued && ui.add(small_button("打开")).clicked() {
                        self.open_output(&task);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&task.link.title).color(INK)).truncate(),
                        )
                        .on_hover_text(&task.link.title);
                    });
                });
            });
            let progress = ui.ctx().animate_value_with_time(
                Id::unique(("progress", &task.id)),
                task.progress,
                0.2,
            );
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(ui.available_width())
                    .desired_height(5.0)
                    .fill(color)
                    .corner_radius(CornerRadius::same(3)),
            );
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} · {}",
                        if task.link.gallery() {
                            "图集"
                        } else {
                            task.link.format()
                        },
                        task.link.quality()
                    ))
                    .size(12.0)
                    .color(MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let detail = match task.state {
                        State::Failed => short(&task.error, 42),
                        State::Working => {
                            let percent = format!("{:.0}%", progress * 100.0);
                            [percent.as_str(), &task.speed, &task.size]
                                .into_iter()
                                .filter(|item| !item.is_empty())
                                .collect::<Vec<_>>()
                                .join(" · ")
                        }
                        State::Done => "已完成".to_owned(),
                        State::Queued => "等待".to_owned(),
                        State::Paused => "已暂停".to_owned(),
                    };
                    ui.add(
                        egui::Label::new(RichText::new(&detail).size(12.0).color(MUTED)).truncate(),
                    )
                    .on_hover_text(if task.error.is_empty() {
                        &detail
                    } else {
                        &task.error
                    });
                });
            });
        });
        ui.add_space(6.0);
    }

    fn settings_panel(&mut self, ui: &mut egui::Ui) {
        let en = self.is_en();
        heading(
            ui,
            if en { "Settings" } else { "设置" },
            if en {
                "Manage download folder, language, preferences, and network."
            } else {
                "管理保存位置、界面语言、下载偏好和网络连接。"
            },
        );

        settings_group(ui, if en { "Language" } else { "界面语言" }, |ui| {
            let current = if self.core.config.english() {
                "English"
            } else {
                "简体中文"
            };
            egui::ComboBox::from_id_salt("ui-language")
                .selected_text(current)
                .width(180.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.core.config.language, "zh".to_owned(), "简体中文");
                    ui.selectable_value(&mut self.core.config.language, "en".to_owned(), "English");
                });
        });

        settings_group(ui, if en { "Download Folder" } else { "保存位置" }, |ui| {
            settings_controls(ui, |ui| {
                let browse_size = Vec2::new(62.0, SETTINGS_CONTROL_HEIGHT);
                ui.add(
                    settings_field(&mut self.core.config.download_dir).desired_width(
                        ui.available_width() - browse_size.x - ui.spacing().item_spacing.x,
                    ),
                );
                if ui
                    .add(small_button(if en { "Browse" } else { "浏览" }).min_size(browse_size))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_folder()
                {
                    self.core.config.download_dir = path.to_string_lossy().into_owned();
                }
            });
        });
        settings_group(ui, "下载偏好", |ui| {
            settings_controls(ui, |ui| {
                numeric(ui, "并发任务", &mut self.core.config.max_tasks, 1, 16);
                numeric(
                    ui,
                    "限速 K/s",
                    &mut self.core.config.speed_limit,
                    0,
                    1_000_000,
                );
                numeric(ui, "合集条数", &mut self.core.config.playlist_limit, 1, 500);
            });
            settings_controls(ui, |ui| {
                ui.label(RichText::new("首选清晰度").color(MUTED));
                ui.add(settings_field(&mut self.core.config.default_quality).desired_width(90.0));
                ui.label(RichText::new("首选格式").color(MUTED));
                ComboBox::from_id_salt("default-format")
                    .width(90.0)
                    .selected_text(&self.core.config.default_format)
                    .show_ui(ui, |ui| {
                        for format in FORMATS {
                            ui.selectable_value(
                                &mut self.core.config.default_format,
                                format.to_owned(),
                                format,
                            );
                        }
                    });
            });
            ui.label(
                RichText::new("解析后会优先选中可用的匹配选项。")
                    .size(12.0)
                    .color(MUTED),
            );
            ui.checkbox(
                &mut self.core.config.download_subtitles,
                if en { "Download subtitles" } else { "下载字幕" },
            );
            ui.checkbox(
                &mut self.core.config.embed_thumbnail,
                if en { "Embed thumbnail" } else { "嵌入视频封面" },
            );
            ui.checkbox(
                &mut self.core.config.open_folder_when_done,
                if en {
                    "Open folder when all downloads finish"
                } else {
                    "全部下载完成后打开目录"
                },
            );
        });
        settings_group(ui, "网页抓取", |ui| {
            ui.checkbox(&mut self.core.config.web_scraping.enabled, "抓取网页资源");
            ui.add_enabled_ui(self.core.config.web_scraping.enabled, |ui| {
                ui.checkbox(
                    &mut self.core.config.web_scraping.dynamic,
                    "启用动态网页抓取（执行网页脚本）",
                )
                .on_hover_text("在后台用 Edge 或 Chrome 运行网页脚本，查找延迟加载的资源。");
                ui.add_enabled(
                    crate::scrape::available(),
                    egui::Checkbox::new(
                        &mut self.core.config.scrape_with_scrapling,
                        "优先使用 Scrapling",
                    ),
                )
                .on_disabled_hover_text("当前版本未包含 Scrapling 组件");
            });
        });
        settings_group(ui, "网络", |ui| {
            if ui
                .checkbox(
                    &mut self.core.config.detect_default_browser,
                    "自动识别系统默认浏览器",
                )
                .on_hover_text("在下方列表中标出 Windows 打开网页使用的浏览器。")
                .changed()
            {
                self.default_browser = if self.core.config.detect_default_browser {
                    crate::browser_choice::system_default()
                } else {
                    None
                };
            }
            settings_controls(ui, |ui| {
                ui.label(RichText::new("浏览器登录状态").color(MUTED));
                let selected = &mut self.core.config.cookie_browser;
                let label = |browser: &crate::browser_choice::Browser| {
                    if self.default_browser.is_some_and(|b| b.key == browser.key) {
                        format!("{}（系统默认）", browser.label)
                    } else {
                        browser.label.to_owned()
                    }
                };
                let current = crate::browser_choice::BROWSERS
                    .iter()
                    .find(|b| b.key == *selected)
                    .map(label)
                    .unwrap_or_else(|| selected.clone());
                ComboBox::from_id_salt("browser-session")
                    .width(212.0)
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(selected, "不使用".into(), "不使用");
                        for browser in self.default_browser.into_iter().chain(
                            crate::browser_choice::BROWSERS
                                .iter()
                                .filter(|b| self.default_browser.is_none_or(|d| d.key != b.key)),
                        ) {
                            ui.selectable_value(selected, browser.key.to_owned(), label(browser));
                        }
                    });
            });
            if self.core.config.detect_default_browser && self.default_browser.is_none() {
                ui.label(
                    RichText::new("未识别到支持的默认浏览器，可从列表选择。")
                        .size(12.0)
                        .color(MUTED),
                );
            }
            egui::CollapsingHeader::new("指定浏览器配置文件").show(ui, |ui| {
                settings_row(
                    ui,
                    "浏览器 Cookie",
                    settings_field(&mut self.core.config.cookie_browser),
                );
            });
            settings_row(
                ui,
                "代理",
                settings_field(&mut self.core.config.proxy).hint_text("留空则不使用代理"),
            );
        });

        settings_controls(ui, |ui| {
            let save = if self.retry_after_settings.is_some() {
                "保存并重新解析"
            } else {
                if en { "Save Settings" } else { "保存设置" }
            };
            if ui.add(primary_button(save)).clicked() {
                self.core.config.max_tasks = self.core.config.max_tasks.clamp(1, 16);
                self.core.config.playlist_limit = self.core.config.playlist_limit.clamp(1, 500);
                self.core.save();
                self.notice = "设置已保存".to_owned();
                if let Some(id) = self.retry_after_settings.take() {
                    self.page = Page::Download;
                    self.reparse(&id);
                }
            }
            if self.notice == "设置已保存" {
                ui.label(RichText::new("已保存").color(GOOD));
            }
        });
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!("{} 条下载记录", self.records.len()))
                .size(12.0)
                .color(MUTED),
        );
        if let Some(line) = self.log_preview.lines().next() {
            ui.add(egui::Label::new(RichText::new(line).size(12.0).color(MUTED)).truncate());
        }
    }
}

impl App for Application {
    fn logic(&mut self, context: &egui::Context, _frame: &mut Frame) {
        self.poll(context);
        let close_requested = context.input(|input| input.viewport().close_requested());
        if self.hidden {
            context.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            if close_requested && !self.force_quit {
                let active = self
                    .tasks
                    .iter()
                    .any(|task| matches!(task.state, State::Queued | State::Working));
                if active {
                    context.send_viewport_cmd(ViewportCommand::CancelClose);
                    context.send_viewport_cmd(ViewportCommand::Visible(false));
                }
            }
        }
        if self.hidden
            && !close_requested
            && !self
                .tasks
                .iter()
                .any(|task| matches!(task.state, State::Queued | State::Working))
        {
            context.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut Frame) {
        let context = ui.ctx().clone();
        if context.input(|input| input.viewport().close_requested()) {
            let active = self
                .tasks
                .iter()
                .any(|task| matches!(task.state, State::Queued | State::Working));
            if active && !self.hidden {
                self.hidden = true;
                context.send_viewport_cmd(ViewportCommand::CancelClose);
                context.send_viewport_cmd(ViewportCommand::Visible(false));
                context.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
                trim_working_set();
                return;
            }
        }
        if self.hidden {
            context.request_repaint_after(Duration::from_millis(250));
            return;
        }
        let narrow = ui.available_width() < 790.0;
        if self.page == Page::Download {
            let dropped = context.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
            if !dropped.is_empty() {
                let paths = dropped
                    .into_iter()
                    .filter_map(|file| {
                        let path = file.path();
                        is_torrent_file(path).then(|| path.to_path_buf())
                    })
                    .collect::<Vec<_>>();
                if paths.is_empty() {
                    self.notice = "只能拖入 .torrent 文件".to_owned();
                } else {
                    self.import_torrents(paths);
                }
            }
        }
        let progress = context.animate_bool_with_time(
            Id::unique("sidebar-expansion"),
            !self.sidebar_collapsed && !narrow,
            0.24,
        );
        let expansion = progress * progress * (3.0 - 2.0 * progress);
        egui::Panel::left("navigation")
            .exact_size(egui::lerp(SIDEBAR_WIDTH, expansion))
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(10, 13)),
            )
            .show(ui, |ui| self.sidebar(ui, expansion, narrow));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(PANEL))
            .show(ui, |ui| {
                self.header(ui);
                if self.page == Page::Download && !self.links.is_empty() {
                    egui::Panel::bottom("composer-dock")
                        .resizable(false)
                        .show_separator_line(false)
                        .frame(
                            egui::Frame::new()
                                .fill(PANEL)
                                .inner_margin(Margin::symmetric(0, 12)),
                        )
                        .show(ui, |ui| {
                            workspace(ui, |ui| self.download_panel(ui, 0.0));
                        });
                }
                let height = ui.available_height();
                if !self.install_error.is_empty() {
                    workspace(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&self.install_error).size(12.0).color(BAD),
                            )
                            .wrap(),
                        );
                    });
                }
                ScrollArea::vertical()
                    .id_salt(self.page.title())
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        workspace(ui, |ui| {
                            ui.add_space(20.0);
                            match self.page {
                                Page::Download if self.links.is_empty() => {
                                    self.download_panel(ui, height)
                                }
                                Page::Download => {
                                    let description = if self.links.iter().any(Link::torrent) {
                                        "种子文件默认全选。可以取消勾选不需要的文件。"
                                    } else {
                                        "每条链接可单独选择清晰度和文件类型。"
                                    };
                                    heading(ui, "解析结果", description);
                                    self.links_panel(ui);
                                }
                                Page::Tasks => self.tasks_panel(ui),
                                Page::Settings => self.settings_panel(ui),
                            }
                            ui.add_space(16.0);
                        });
                    });
            });
        let busy = self.links.iter().any(|link| link.busy)
            || self
                .tasks
                .iter()
                .any(|task| matches!(task.state, State::Queued | State::Working))
            || self.installing
            || self.hidden;
        if busy {
            context.request_repaint_after(Duration::from_millis(80));
        }
    }
}

fn style(context: &CreationContext<'_>) {
    context.egui_ctx.global_style_mut(|style| {
        style.animation_time = 0.18;
        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::new(14.0, egui::FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::new(14.0, egui::FontFamily::Proportional),
        );
        style.visuals.widgets.noninteractive.bg_fill = PANEL;
        style.visuals.widgets.inactive.bg_fill = PANEL;
        style.visuals.widgets.hovered.bg_fill = ACCENT_SOFT;
        style.visuals.widgets.active.bg_fill = ACCENT_SOFT;
        style.visuals.widgets.open.bg_fill = ACCENT_SOFT;
        style.visuals.widgets.noninteractive.fg_stroke.color = LINE;
        style.visuals.widgets.noninteractive.bg_stroke.color = LINE;
        style.visuals.selection.bg_fill = Color32::from_rgb(220, 233, 253);
        style.visuals.selection.stroke.color = FOCUS;
        style.visuals.override_text_color = Some(INK);
        style.visuals.hyperlink_color = FOCUS;
        style.visuals.window_fill = PANEL;
        style.visuals.panel_fill = PANEL;
        style.spacing.item_spacing = Vec2::splat(8.0);
        style.spacing.button_padding = Vec2::new(12.0, 7.0);
    });
}

fn load_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../resources/app.ico");
    let cursor = std::io::Cursor::new(bytes);
    let decoder = image::codecs::ico::IcoDecoder::new(cursor).ok()?;
    let image = image::DynamicImage::from_decoder(decoder)
        .ok()?
        .into_rgba8();
    Some(egui::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

impl Tray {
    fn new(icon_data: egui::IconData) -> Result<Self, String> {
        let icon = Icon::from_rgba(icon_data.rgba, icon_data.width, icon_data.height)
            .map_err(|error| format!("{error:?}"))?;
        let menu = Menu::new();
        let show = MenuItem::with_id(MENU_SHOW, "显示", true, None);
        let quit = MenuItem::with_id(MENU_QUIT, "退出", true, None);
        menu.append(&show).map_err(|error| error.to_string())?;
        menu.append(&quit).map_err(|error| error.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip("JiuDown")
            .with_menu(Box::new(menu))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            _icon: tray,
            show,
            quit,
        })
    }
}

fn frame(ui: &mut egui::Ui, fill: Color32, content: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(15))
        .inner_margin(Margin::same(14));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui);
    });
}

fn workspace(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    let width = (ui.available_width() - 44.0).clamp(1.0, 760.0);
    ui.vertical_centered(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            content(ui);
        });
    });
}

fn heading(ui: &mut egui::Ui, title: &str, description: &str) {
    ui.label(RichText::new(title).size(26.0).strong().color(INK));
    ui.label(RichText::new(description).color(MUTED));
    ui.add_space(14.0);
}

fn settings_group(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    ui.separator();
    ui.add_space(8.0);
    ui.label(RichText::new(title).strong().color(INK));
    ui.add_space(4.0);
    content(ui);
    ui.add_space(16.0);
}

fn settings_field(value: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(value)
        .frame(
            egui::Frame::new()
                .fill(SURFACE)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(7)
                .inner_margin(Margin::symmetric(10, 3)),
        )
        .align(egui::Align2::LEFT_CENTER)
        .min_size(Vec2::new(0.0, SETTINGS_CONTROL_HEIGHT))
}

fn settings_row(ui: &mut egui::Ui, label: &str, field: egui::TextEdit<'_>) {
    settings_controls(ui, |ui| {
        let caption = ui
            .allocate_ui_with_layout(
                Vec2::new(112.0, SETTINGS_CONTROL_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(112.0);
                    ui.label(RichText::new(label).color(MUTED))
                },
            )
            .inner;
        let field = ui.add(field.min_size(Vec2::new(240.0, SETTINGS_CONTROL_HEIGHT)));
        field.labelled_by(caption.id);
    });
}

fn settings_controls(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), SETTINGS_CONTROL_HEIGHT),
        Layout::left_to_right(Align::Center),
        content,
    );
}

fn icon_button(ui: &mut egui::Ui, glyph: Glyph, label: &str) -> egui::Response {
    let (rect, response) = nav_button(ui, 32.0, label, false);
    paint_glyph(ui.painter(), rect.center(), glyph, MUTED);
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
}

fn nav_button(
    ui: &mut egui::Ui,
    width: f32,
    label: &str,
    selected: bool,
) -> (egui::Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label)
    });
    let painter = ui.painter();
    if selected || response.hovered() {
        painter.rect_filled(rect, 8, ACCENT_SOFT);
    }
    if response.has_focus() {
        painter.rect_stroke(rect, 8, Stroke::new(1.0, FOCUS), egui::StrokeKind::Inside);
    }
    (rect, response)
}

fn nav_row(
    ui: &mut egui::Ui,
    glyph: Glyph,
    label: &str,
    selected: bool,
    expansion: f32,
    count: Option<usize>,
) -> egui::Response {
    let width = ui.available_width() - 4.0 * (1.0 - expansion);
    let (rect, response) = nav_button(ui, width.max(32.0), label, selected);
    let painter = ui.painter().with_clip_rect(rect);
    let opacity = egui::remap_clamp(expansion, 0.32..=0.72, 0.0..=1.0);
    let center = rect.left_center() + Vec2::new(17.0, 0.0);
    paint_glyph(&painter, center, glyph, if selected { INK } else { MUTED });
    if opacity > 0.0 {
        painter.text(
            rect.left_center() + Vec2::new(34.0, 0.0),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(14.0),
            INK.gamma_multiply(opacity),
        );
        if let Some(count) = count {
            painter.text(
                rect.right_center() - Vec2::new(9.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                count,
                FontId::proportional(12.0),
                MUTED.gamma_multiply(opacity),
            );
        }
    }
    if count.is_some() && opacity < 1.0 {
        painter.circle_filled(
            center + Vec2::new(10.0, -12.0),
            2.5,
            GOOD.gamma_multiply(1.0 - opacity),
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if let Some(count) = count {
            format!("{label} · {count} 项进行中")
        } else {
            label.to_owned()
        })
}

fn paint_glyph(painter: &egui::Painter, center: egui::Pos2, glyph: Glyph, color: Color32) {
    let stroke = Stroke::new(1.35, color);
    let point = |x, y| center + Vec2::new(x, y);
    let line = |from, to| painter.line_segment([from, to], stroke);
    let outline = |min, max| {
        painter.rect_stroke(
            egui::Rect::from_min_max(min, max),
            2,
            stroke,
            egui::StrokeKind::Middle,
        )
    };
    match glyph {
        Glyph::Sidebar => {
            outline(point(-7.0, -6.0), point(7.0, 6.0));
            line(point(-2.0, -6.0), point(-2.0, 6.0));
        }
        Glyph::Compose => {
            outline(point(-7.0, -7.0), point(7.0, 7.0));
            line(point(-3.0, 0.0), point(3.0, 0.0));
            line(point(0.0, -3.0), point(0.0, 3.0));
        }
        Glyph::Queue => {
            for offset in [-5.0, 0.0, 5.0] {
                painter.circle_filled(point(-6.0, offset), 1.0, color);
                line(point(-2.0, offset), point(7.0, offset));
            }
        }
        Glyph::Settings => {
            for (offset, knob) in [(-4.0, -2.5), (4.0, 2.5)] {
                line(point(-7.0, offset), point(7.0, offset));
                painter.circle_filled(point(knob, offset), 2.5, color);
            }
        }
    }
}

fn primary_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(0.0, PRIMARY_BUTTON_HEIGHT))
}

fn small_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(INK))
        .fill(PANEL)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(7))
}

fn numeric<T>(ui: &mut egui::Ui, label: &str, value: &mut T, min: T, max: T)
where
    T: egui::emath::Numeric + std::fmt::Display,
{
    ui.label(RichText::new(label).color(MUTED));
    ui.add(
        egui::DragValue::new(value)
            .range(min..=max)
            .speed(1)
            .min_size(Vec2::new(48.0, SETTINGS_CONTROL_HEIGHT)),
    );
}

fn is_torrent_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
}

fn file_size(bytes: u64) -> String {
    for (unit, factor) in [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if bytes >= factor {
            return format!("{:.2} {unit}", bytes as f64 / factor as f64);
        }
    }
    format!("{bytes} B")
}

fn preferred_quality(levels: &[crate::model::Level], preferred: &str) -> usize {
    levels
        .iter()
        .position(|level| level.label == preferred)
        .or_else(|| {
            preferred
                .trim_end_matches('P')
                .parse::<u32>()
                .ok()
                .and_then(|wanted| {
                    levels
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, level)| level.height.abs_diff(wanted))
                        .map(|(index, _)| index)
                })
        })
        .unwrap_or(0)
}

fn state_color(state: State) -> Color32 {
    match state {
        State::Queued | State::Paused => MUTED,
        State::Working => ACCENT,
        State::Done => GOOD,
        State::Failed => BAD,
    }
}

fn short(text: &str, limit: usize) -> String {
    let value = text.trim();
    if value.chars().count() <= limit {
        return value.to_owned();
    }
    format!(
        "{}…",
        value
            .chars()
            .take(limit.saturating_sub(1))
            .collect::<String>()
    )
}

fn read_log_tail(path: &std::path::Path, max_lines: usize, max_bytes: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};

    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let Ok(len) = file.metadata().map(|meta| meta.len()) else {
        return String::new();
    };
    if len == 0 || max_lines == 0 || max_bytes == 0 {
        return String::new();
    }
    let start = len.saturating_sub(max_bytes);
    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::with_capacity((len - start) as usize);
    if file.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let slice = if start > 0 {
        match buf.iter().position(|&b| b == b'\n') {
            Some(pos) if pos + 1 < buf.len() => &buf[pos + 1..],
            _ => &buf[..],
        }
    } else {
        &buf[..]
    };
    String::from_utf8_lossy(slice)
        .lines()
        .rev()
        .take(max_lines)
        .collect::<Vec<_>>()
        .join("\n")
}

fn load_records(root: &std::path::Path) -> Vec<String> {
    let _ = root;
    std::fs::read_to_string(paths::data().join("records.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_records(root: &std::path::Path, records: &[String]) {
    let _ = root;
    let data = paths::data();
    let _ = std::fs::create_dir_all(&data);
    if let Ok(text) = serde_json::to_string_pretty(records) {
        let _ = std::fs::write(data.join("records.json"), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_batch_download_consume_ready_cards_once() {
        let ready = |url: &str| {
            let mut link = Link::new(url.to_owned(), 2);
            link.busy = false;
            link.resolved = true;
            link
        };
        let mut first = ready("https://example.org/first.mp4");
        first.quality_index = 2;
        let id = first.id.clone();
        let second = ready("https://example.org/second.mp4");
        let mut page = ready("https://example.org/page");
        page.page_manifest = Some(PageManifest::default());
        let pending = Link::new("https://example.org/pending".to_owned(), 0);
        let mut failed = ready("https://example.org/error");
        failed.error = "解析失败".to_owned();
        let torrent = ready("https://example.org/files.torrent");
        let mut links = vec![first, second, page, pending, failed, torrent];
        let mut tasks = Vec::new();
        queue_ready(&mut links, &mut tasks, Some(&id));
        queue_ready(&mut links, &mut tasks, Some(&id));
        assert!(!links.iter().any(|l| l.id == id));
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].state, State::Queued);
        assert_eq!(
            (tasks[0].link.format_index, tasks[0].link.quality_index),
            (2, 2)
        );
        queue_ready(&mut links, &mut tasks, None);
        queue_ready(&mut links, &mut tasks, None);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[1].link.url, "https://example.org/second.mp4");
        assert_eq!(links.len(), 4);
        assert!(links.iter().all(|l| !l.ready()));
    }

    #[test]
    fn resource_picker_opens_secondary_rows_and_adds_them_on_request() {
        let page = url::Url::parse("https://example.org/").unwrap();
        let mut manifest = crate::static_page::extract(
            &page,
            "<video src='film.mp4'></video><link rel='icon' href='favicon.ico'><a href='body.woff2'>body.woff2</a>",
        );
        manifest.prepare_choices();
        let context = egui::Context::default();
        let mut time = 0.0;
        let mut added = Vec::new();
        let mut frame = |click: Option<egui::Pos2>| {
            time += 0.5;
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 480.0),
                )),
                time: Some(time),
                ..Default::default()
            };
            if let Some(pos) = click {
                input.events.push(egui::Event::PointerMoved(pos));
                for pressed in [true, false] {
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    });
                }
            }
            let mut out = context.run_ui(input, |ui| match resource_picker(ui, &mut manifest) {
                ResourceAction::AddSelected(items) | ResourceAction::DownloadAll(items) => {
                    added.extend(items);
                }
                ResourceAction::None => {}
            });
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.job.text.clone(), t.visual_bounding_rect().center()))
                    }
                    _ => None,
                })
                .collect::<std::collections::HashMap<_, _>>()
        };
        let closed = frame(None);
        assert!(closed.contains_key("视频") && closed.contains_key("film.mp4"));
        assert!(closed.contains_key("已选 1 项"));
        assert!(!closed.contains_key("字体") && !closed.contains_key("图标"));
        frame(Some(closed["其他资源 · 2 项"]));
        let open = frame(None);
        assert!(open.contains_key("字体") && open.contains_key("图标"));
        assert!(open.contains_key("body.woff2") && open.contains_key("favicon.ico"));
        frame(Some(open["全选"]));
        let selected = frame(None);
        assert!(selected.contains_key("已选 3 项"));
        frame(Some(selected["添加所选"]));
        assert_eq!(added.len(), 3);
        assert!(manifest.resources.is_empty());
    }

    #[test]
    fn pasted_share_text_keeps_only_first_url() {
        assert_eq!(
            first_url("标题 https://example.com/video?a=1 其他文字"),
            Some("https://example.com/video?a=1".to_owned())
        );
        assert_eq!(
            first_url("<https://example.com/v>"),
            Some("https://example.com/v".to_owned())
        );
        assert_eq!(first_url("没有链接"), None);
        assert_eq!(
            first_url("标题 BV1xx411c7mD 分享"),
            Some("https://www.bilibili.com/video/BV1xx411c7mD".to_owned())
        );
        assert_eq!(
            first_url("av170001"),
            Some("https://www.bilibili.com/video/av170001".to_owned())
        );
    }

    #[test]
    fn pasted_magnet_preserves_the_tracker_and_hash() {
        let uri = "magnet:?xt=urn:btih:abc01234567890abc01234567890abc012345678&tr=udp%3A%2F%2Ftracker.example%3A80";
        assert_eq!(first_url(&format!("分享 <{uri}>")).as_deref(), Some(uri));
    }

    #[test]
    fn preferred_quality_falls_back_to_nearest_available_height() {
        let levels = vec![
            crate::model::Level {
                label: "1080P".to_owned(),
                selector: "1".to_owned(),
                height: 1080,
            },
            crate::model::Level {
                label: "480P".to_owned(),
                selector: "2".to_owned(),
                height: 480,
            },
        ];
        assert_eq!(preferred_quality(&levels, "720P"), 1);
        assert_eq!(preferred_quality(&levels, "1080P"), 0);
    }

    #[test]
    fn share_text_keeps_urls_and_discards_titles() {
        let input =
            "一个视频标题 https://example.com/v/1?x=2 复制此链接\nhttps://example.com/gallery";
        let urls: Vec<String> = input.lines().filter_map(first_url).collect();
        assert_eq!(urls.len(), 2);
        assert_eq!(urls[0], "https://example.com/v/1?x=2");
        assert_eq!(urls[1], "https://example.com/gallery");
    }

    #[test]
    fn read_log_tail_reads_only_bounded_suffix_lines() {
        use std::io::Write;

        let mut file = tempfile::NamedTempFile::new().unwrap();
        for idx in 1..=500 {
            writeln!(file, "line-{idx:04} 日志内容 padding-padding-padding").unwrap();
        }
        file.flush().unwrap();

        let tail = read_log_tail(file.path(), 4, 8192);
        let lines: Vec<&str> = tail.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("line-0500 "));
        assert!(lines[1].starts_with("line-0499 "));
        assert!(lines[2].starts_with("line-0498 "));
        assert!(lines[3].starts_with("line-0497 "));

        // Also verify small window drops partial leading line cleanly
        let small = read_log_tail(file.path(), 2, 128);
        let small_lines: Vec<&str> = small.lines().collect();
        assert_eq!(small_lines.len(), 2);
        assert!(small_lines[0].starts_with("line-0500 "));
        assert!(small_lines[1].starts_with("line-0499 "));
    }

    #[test]
    fn bounded_list_pagination_clamps_and_advances() {
        assert_eq!(bounded_slice_len(12, 0), 12);
        assert_eq!(bounded_slice_len(200, LIST_PAGE_SIZE), LIST_PAGE_SIZE);
        let next = next_page_limit(LIST_PAGE_SIZE, 120);
        assert_eq!(next, LIST_PAGE_SIZE * 2);
        assert_eq!(next_page_limit(next, 120), 120);
    }

    #[test]
    fn prepend_log_preview_enforces_line_and_byte_bounds() {
        let mut preview = String::new();
        for idx in 1..=10 {
            preview = prepend_log_preview(&preview, &format!("完成：item-{idx}"), 4, 8192);
        }
        let lines: Vec<&str> = preview.lines().collect();
        assert_eq!(lines, vec!["完成：item-10", "完成：item-9", "完成：item-8", "完成：item-7"]);

        let tight = prepend_log_preview("old", "中文标题很长很长", 4, 9);
        assert!(tight.len() <= 9);
        assert!(!tight.is_empty());
    }

    #[test]
    fn trim_working_set_is_safe_to_invoke() {
        trim_working_set();
    }
}
