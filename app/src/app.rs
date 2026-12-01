use crate::view::MapView;

/// The sharpest the styled map is rendered (canvas pixels per world cell).
/// The web renders more slowly and has less memory, so it stops lower.
#[cfg(not(target_arch = "wasm32"))]
const MAX_RENDER_SCALE: usize = 6;
#[cfg(target_arch = "wasm32")]
const MAX_RENDER_SCALE: usize = 4;
/// The cap while playing or dragging, so each year redraws quickly.
const BUSY_RENDER_SCALE: usize = 3;
use eframe::egui::{self, Color32, ColorImage, Rect, Stroke, TextureHandle, TextureOptions};
use worldgen_core::{
    BoundaryKind, Heightmap, PlateKind, World, WorldConfig, MAX_DROPLETS, MAX_PLATES,
    MAX_RIVER_THRESHOLD, MAX_TEMPERATURE_OFFSET, MIN_PLATES, MIN_RIVER_THRESHOLD,
    MIN_TEMPERATURE_OFFSET,
};

/// Erosion rounds (4096 droplets each) to run per frame while erosion is in
/// progress: enough to finish quickly, few enough to keep the UI responsive.
#[cfg(not(target_arch = "wasm32"))]
const EROSION_ROUNDS_PER_FRAME: usize = 6;
#[cfg(target_arch = "wasm32")]
const EROSION_ROUNDS_PER_FRAME: usize = 1;

/// Height change at which the erosion-change view saturates.
const EROSION_CHANGE_SCALE: f32 = 0.04;

use crate::link;
use crate::render::{self, Rgb};
use crate::setup::SetupPanel;
use crate::style::Canvas;
use crate::style::{all_styles, MapStyle};
use crate::timeline::{self, Timeline};
use worldgen_core::history::HistoryState;

/// What the central panel shows. Every pipeline stage gets an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DebugView {
    /// Final heightmap coloured by elevation relative to sea level.
    Terrain,
    /// Tectonics stage: plate regions, boundary types and drift.
    Plates,
    /// Tectonics stage: the relief it contributes.
    TectonicRelief,
    /// Noise stage: raw fractal noise.
    Noise,
    /// Final heightmap in greyscale.
    Heightmap,
    /// Erosion stage: where material was removed and deposited.
    ErosionChange,
    /// Climate stage: mean temperature.
    Temperature,
    /// Climate stage: annual precipitation.
    Precipitation,
    /// Climate stage: prevailing winds.
    Wind,
    /// Hydrology stage: flow accumulation, lakes and rivers.
    Drainage,
    /// Biome stage: biome per cell.
    Biomes,
    /// Habitability stage: how good each cell is to live on.
    Habitability,
    /// Peoples stage: homelands, origins and names.
    Peoples,
    /// Settlements stage: sites by rank over the homelands.
    Settlements,
    /// Realms stage: the political map at year 0.
    Realms,
    /// History stage: realms at the slider year.
    HistoryRealms,
    /// Resources stage: deposits.
    Resources,
    /// Roads stage: roads, river links and sea lanes.
    Network,
    /// History stage: trade flows at the slider year.
    Trade,
    /// History stage: alliances, wars, pacts and vassals at the slider year.
    Diplomacy,
    /// Landmarks stage: dens, ruins, nexuses, drowned cities, leylines and
    /// the Blight at the slider year.
    Landmarks,
    /// History stage: disasters and their aftermath at the slider year.
    Disasters,
}

impl DebugView {
    const ALL: [DebugView; 22] = [
        DebugView::Terrain,
        DebugView::Plates,
        DebugView::TectonicRelief,
        DebugView::Noise,
        DebugView::Heightmap,
        DebugView::ErosionChange,
        DebugView::Temperature,
        DebugView::Precipitation,
        DebugView::Wind,
        DebugView::Drainage,
        DebugView::Biomes,
        DebugView::Habitability,
        DebugView::Peoples,
        DebugView::Settlements,
        DebugView::Realms,
        DebugView::HistoryRealms,
        DebugView::Resources,
        DebugView::Network,
        DebugView::Trade,
        DebugView::Diplomacy,
        DebugView::Landmarks,
        DebugView::Disasters,
    ];

    fn label(self) -> &'static str {
        match self {
            DebugView::Terrain => "Terrain",
            DebugView::Plates => "Tectonic plates",
            DebugView::TectonicRelief => "Tectonic relief",
            DebugView::Noise => "Fractal noise",
            DebugView::Heightmap => "Heightmap (greyscale)",
            DebugView::ErosionChange => "Erosion change",
            DebugView::Temperature => "Temperature",
            DebugView::Precipitation => "Precipitation",
            DebugView::Wind => "Prevailing winds",
            DebugView::Drainage => "Drainage (flow accumulation)",
            DebugView::Biomes => "Biomes",
            DebugView::Habitability => "Habitability",
            DebugView::Peoples => "Peoples",
            DebugView::Settlements => "Settlements",
            DebugView::Realms => "Realms",
            DebugView::HistoryRealms => "Realms by year",
            DebugView::Resources => "Resources",
            DebugView::Network => "Roads and sea lanes",
            DebugView::Trade => "Trade by year",
            DebugView::Diplomacy => "Diplomacy by year",
            DebugView::Landmarks => "Landmarks and the Blight",
            DebugView::Disasters => "Disasters by year",
        }
    }
}

pub struct WorldGenApp {
    /// What the controls are editing; applied to `world` via `World::update`.
    config: WorldConfig,
    world: World,
    seed_text: String,
    seed_error: Option<String>,
    setup: SetupPanel,
    /// A message for the user (a bad share link, a copied link).
    notice: Option<String>,
    /// Export settings: PNG scale (canvas pixels per cell), decorations,
    /// and whether the JSON carries per-cell grids.
    export_scale: usize,
    export_decorations: bool,
    export_grids: bool,
    chronicle: crate::chronicle_panel::ChroniclePanel,
    /// Zoom and pan of the map.
    map_view: MapView,
    /// Panels shown, and full-screen (map only) mode.
    show_controls: bool,
    /// Interface text size (egui zoom) and map lettering size.
    text_size: f32,
    label_scale: f32,
    show_feed: bool,
    full_screen: bool,
    /// The browser has been in full screen since we asked (web only).
    #[cfg(target_arch = "wasm32")]
    browser_was_full_screen: bool,
    /// When the zoom or pan last changed (seconds), to wait for it to
    /// settle before re-rendering sharper.
    view_changed_at: f64,
    /// The panel and the map's screen rectangle as last drawn.
    last_map: Option<(Rect, Rect)>,
    timelapse: crate::timelapse_panel::TimelapsePanel,
    /// The config last written to the browser address bar.
    linked_config: Option<WorldConfig>,
    /// Finished-map styles; `style` picks one, or `None` for a debug view.
    styles: Vec<Box<dyn MapStyle>>,
    style: Option<usize>,
    view: DebugView,
    /// Show the terrain as it was before erosion (Terrain and Heightmap views).
    before_erosion: bool,
    texture: Option<TextureHandle>,
    /// Set when the image needs redrawing (new world, view, year or colouring).
    texture_dirty: bool,
    timeline: Timeline,
    /// History state at the timeline's year (cached; stepped forward while
    /// playing).
    state: Option<HistoryState>,
    /// The current style's year-independent layers, cached per world.
    /// Rendered landscapes by scale (canvas pixels per cell), most recent
    /// last; two are kept so playback can drop to a coarser one and back.
    landscapes: Vec<(usize, Canvas)>,
    /// The scale the styled map is rendered at, chosen from how large it is
    /// on screen (see `sharpen`).
    render_scale: usize,
    /// A sharper render is waiting for the view to settle.
    sharpening: bool,
    /// The state at the end of history, for naming realms and settlements
    /// in the event feed.
    names: Option<HistoryState>,
    /// The age the cartouche counts years in, named in the dominant people's
    /// language.
    era: String,
    /// The realm whose details window is open.
    selected_realm: Option<u16>,
}

impl WorldGenApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        timeline::register_fonts(&cc.egui_ctx);
        let (config, notice) = link::startup_config();
        // Show a map straight away and erode in the background with progress,
        // rather than blocking start-up on erosion.
        let mut world = World::generate(&WorldConfig {
            erosion: worldgen_core::config::ErosionConfig {
                droplets: 0,
                ..config.erosion.clone()
            },
            ..config.clone()
        });
        world.set_config(&config);
        Self {
            seed_text: config.seed.to_string(),
            config,
            world,
            seed_error: None,
            setup: SetupPanel::default(),
            notice,
            linked_config: None,
            styles: all_styles(),
            style: Some(0),
            view: DebugView::Terrain,
            before_erosion: false,
            texture: None,
            texture_dirty: true,
            timeline: Timeline::default(),
            state: None,
            landscapes: Vec::new(),
            render_scale: 2,
            sharpening: false,
            names: None,
            era: String::new(),
            selected_realm: None,
            export_scale: 2,
            export_decorations: true,
            export_grids: false,
            chronicle: Default::default(),
            map_view: MapView::default(),
            show_controls: true,
            text_size: 1.0,
            label_scale: 1.0,
            show_feed: true,
            full_screen: false,
            #[cfg(target_arch = "wasm32")]
            browser_was_full_screen: false,
            view_changed_at: 0.0,
            last_map: None,
            timelapse: Default::default(),
        }
    }

    /// Drops everything cached from the previous world.
    fn world_changed(&mut self) {
        self.texture_dirty = true;
        self.state = None;
        self.landscapes.clear();
        self.names = None;
        self.era.clear();
        self.timeline.selected = None;
        self.selected_realm = None;
        self.chronicle.reset();
        self.timeline.year = self.timeline.year.min(self.world.history.years);
    }

    /// Whether the history shown is up to date with the world.
    fn history_ready(&self) -> bool {
        self.world.history_progress().is_none()
    }

    /// Brings the cached state to the timeline's year: steps forward from
    /// the cached state when close (smooth playback), otherwise looks it up
    /// from the nearest snapshot. While history is being re-simulated, shows
    /// the world as it stands at year 0.
    fn ensure_state(&mut self) {
        if self.era.is_empty() {
            self.era = era_name(&self.world);
        }
        if !self.history_ready() {
            if self
                .state
                .as_ref()
                .is_none_or(|s| s.year != 0 || s.applied != 0)
            {
                self.state = Some(HistoryState::initial(
                    &self.world.realms,
                    &self.world.settlements,
                    &self.world.landmarks,
                ));
            }
            return;
        }
        let year = self.timeline.year.min(self.world.history.years);
        match &mut self.state {
            Some(state) if state.year == year && state.applied > 0 => {}
            Some(state) if year > state.year && year - state.year <= 300 && state.applied > 0 => {
                self.world.history.advance_state(state, year);
            }
            _ => self.state = Some(self.world.history.state_at(year)),
        }
        if self.names.is_none() {
            self.names = Some(self.world.history.state_at(self.world.history.years));
        }
        if self.era.is_empty() {
            self.era = era_name(&self.world);
        }
    }

    /// Brings the world up to date with `config`, re-running only what changed.
    /// Runs cheap stages at once; erosion and later stages continue over the
    /// next frames (see `advance_pipeline`).
    fn apply_config(&mut self) {
        let run = self.world.set_config(&self.config);
        if run != Default::default() {
            self.world_changed();
        }
    }

    /// Continues queued erosion a few rounds per frame.
    fn advance_pipeline(&mut self, ctx: &egui::Context) {
        if self.world.is_ready() {
            return;
        }
        let erosion_before = self.world.erosion_progress().is_some();
        let ready = self.world.advance(EROSION_ROUNDS_PER_FRAME);
        if ready || (erosion_before && self.world.erosion_progress().is_none()) {
            self.world_changed();
        }
        ctx.request_repaint();
    }

    /// The terrain to show: eroded, or the pre-erosion heightmap.
    fn shown_terrain(&self) -> &Heightmap {
        if self.before_erosion {
            &self.world.heightmap
        } else {
            &self.world.terrain
        }
    }

    fn regenerate(&mut self) {
        match self.seed_text.trim().parse::<u64>() {
            Ok(seed) => {
                self.seed_error = None;
                self.config.seed = seed;
                self.apply_config();
            }
            Err(_) => {
                self.seed_error = Some(format!(
                    "Seed must be a whole number from 0 to {}.",
                    u64::MAX
                ));
            }
        }
    }

    /// Text size for the whole interface, and lettering size on the map.
    fn readability_controls(&mut self, ui: &mut egui::Ui) {
        const SIZES: [(f32, &str); 3] = [(1.0, "Normal"), (1.25, "Large"), (1.5, "Larger")];
        ui.horizontal(|ui| {
            ui.label("Text");
            for (size, name) in SIZES {
                if ui.radio(self.text_size == size, name).clicked() && self.text_size != size {
                    self.text_size = size;
                    // Applied here (not every frame) so Ctrl +/- still works.
                    ui.ctx().set_zoom_factor(size);
                }
            }
        });
        if self.style.is_some() {
            ui.horizontal(|ui| {
                ui.label("Labels");
                for (size, name) in SIZES {
                    if ui.radio(self.label_scale == size, name).clicked()
                        && self.label_scale != size
                    {
                        self.label_scale = size;
                        self.texture_dirty = true;
                    }
                }
            });
        }
    }

    fn export_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Scale");
            for scale in [1, 2, 4] {
                ui.radio_value(&mut self.export_scale, scale, format!("{scale}×"));
            }
        });
        ui.checkbox(
            &mut self.export_decorations,
            "Cartouche, compass, scale bar",
        );
        if ui.button("Export PNG…").clicked() {
            self.notice = Some(match self.export_png() {
                Ok(true) => "Map saved.".into(),
                Ok(false) => "Export cancelled.".into(),
                Err(e) => e,
            });
        }
        ui.add_space(4.0);
        ui.checkbox(&mut self.export_grids, "Include per-cell grids");
        if ui.button("Export JSON…").clicked() {
            let json =
                worldgen_core::export::WorldExport::new(&self.world, self.export_grids).to_json();
            let name = format!("world-{}.json", self.world.config.seed);
            self.notice = Some(
                match crate::export::save(&name, "JSON", "json", json.as_bytes()) {
                    Ok(true) => "World saved.".into(),
                    Ok(false) => "Export cancelled.".into(),
                    Err(e) => e,
                },
            );
        }
    }

    /// Exactly what the map shows (style or debug view, slider year) at the
    /// chosen scale, with decorations on styled maps if asked for.
    fn export_png(&mut self) -> Result<bool, String> {
        self.ensure_state();
        let year = self.state.as_ref().map_or(0, |s| s.year);
        let scale = self.export_scale.max(1);
        let (w, h, rgb) = match self.style.and_then(|i| self.styles.get(i)) {
            Some(style) => {
                let state = self.state.as_ref().expect("ensure_state fills it");
                let mut canvas = style
                    .scaled(scale)
                    .labelled(self.label_scale)
                    .render(&self.world, state);
                if self.export_decorations {
                    if self.era.is_empty() {
                        self.era = era_name(&self.world);
                    }
                    let title = world_name(&self.world);
                    let subtitle = format!("in the year {year} of the Age of {}", self.era);
                    crate::style::decorate(
                        &mut canvas,
                        &crate::style::Decorations {
                            title: &title,
                            subtitle: &subtitle,
                            leagues_per_cell: 512.0 / self.world.config.width.max(1) as f32,
                            cell_px: scale as f32,
                        },
                    );
                }
                (canvas.width, canvas.height, canvas.to_rgb8())
            }
            None => crate::export::upscale(&self.render_view(), scale),
        };
        let bytes = crate::export::png(w, h, &rgb)?;
        let name = format!("world-{}-year-{year}.png", self.world.config.seed);
        crate::export::save(&name, "PNG image", "png", &bytes)
    }

    fn render_view(&mut self) -> ColorImage {
        self.ensure_state();
        let state = self.state.as_ref().expect("ensure_state fills it");
        if let Some(style) = self.style.and_then(|i| self.styles.get(i)) {
            let scale = self.render_scale;
            let style = style.scaled(scale).labelled(self.label_scale);
            let world = &self.world;
            if !self.landscapes.iter().any(|(s, _)| *s == scale) {
                self.landscapes.push((scale, style.render_landscape(world)));
                if self.landscapes.len() > 2 {
                    self.landscapes.remove(0);
                }
            }
            let landscape = &self
                .landscapes
                .iter()
                .find(|(s, _)| *s == scale)
                .expect("just rendered")
                .1;
            let canvas = style.render_year(world, state, landscape);
            return ColorImage::from_rgb([canvas.width, canvas.height], &canvas.to_rgb8());
        }
        let (w, h) = (self.world.config.width, self.world.config.height);
        let sea = self.world.config.terrain.sea_level;
        let (map, climate) = (&self.world.terrain, &self.world.climate);
        match self.view {
            DebugView::Terrain if self.before_erosion => {
                render::hypsometric(&self.world.heightmap, sea)
            }
            DebugView::Terrain => render::terrain_with_lakes(map, &self.world.hydrology, sea),
            DebugView::Plates => render::plates(&self.world.tectonics),
            DebugView::TectonicRelief => {
                render::stretched_greyscale(w, h, &self.world.tectonics.elevation)
            }
            DebugView::Noise => render::stretched_greyscale(w, h, &self.world.noise),
            DebugView::Heightmap => render::greyscale(self.shown_terrain()),
            DebugView::ErosionChange => render::erosion_change(
                &self.world.heightmap,
                &self.world.terrain,
                EROSION_CHANGE_SCALE,
            ),
            DebugView::Temperature => render::temperature(climate, map, sea),
            DebugView::Precipitation => render::precipitation(climate, map, sea),
            DebugView::Wind => render::wind_background(map, sea),
            DebugView::Drainage => render::flow_accumulation(map, &self.world.hydrology, sea),
            DebugView::Biomes => render::biomes(&self.world.biomes),
            DebugView::Habitability => render::habitability(&self.world),
            DebugView::Peoples | DebugView::Settlements => render::peoples(&self.world),
            DebugView::Realms => render::realms(&self.world),
            DebugView::HistoryRealms | DebugView::Diplomacy => {
                render::realms_at(&self.world, state)
            }
            DebugView::Landmarks => render::landmarks_at(&self.world, state),
            DebugView::Disasters => render::disasters_at(&self.world, state),
            DebugView::Resources | DebugView::Network | DebugView::Trade => {
                render::wind_background(map, sea)
            }
        }
    }

    fn side_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("controls")
            .resizable(false)
            .exact_width(230.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.controls(ui));
            });
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.heading("World");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("World setup…").clicked() {
                self.setup.open_with(&self.config);
            }
            if ui.button("Copy share link").clicked() {
                ui.ctx().copy_text(link::link_for(&self.config));
                self.notice = Some("Link copied to the clipboard.".into());
            }
        });
        ui.horizontal(|ui| {
            ui.toggle_value(&mut self.chronicle.open, "Chronicle");
            ui.toggle_value(&mut self.timelapse.open, "Time-lapse");
        });
        egui::CollapsingHeader::new("Export")
            .default_open(false)
            .show(ui, |ui| self.export_controls(ui));
        if let Some(notice) = &self.notice {
            ui.weak(notice);
        }
        ui.add_space(8.0);

        ui.label("Seed");
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.seed_text)
                .desired_width(f32::INFINITY)
                .hint_text("e.g. 42"),
        );
        let pressed_enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if let Some(error) = &self.seed_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(4.0);
        let clicked = ui
            .add_sized(
                [ui.available_width(), 28.0],
                egui::Button::new("Regenerate"),
            )
            .clicked();
        if clicked || pressed_enter {
            self.regenerate();
        }

        ui.add_space(12.0);
        ui.separator();
        ui.spacing_mut().slider_width = ui.available_width() - 56.0;

        ui.label("Tectonic plates");
        let plates = ui.add(egui::Slider::new(
            &mut self.config.tectonics.plate_count,
            MIN_PLATES..=MAX_PLATES,
        ));
        if plates.changed() {
            self.apply_config();
        }

        ui.add_space(6.0);
        ui.label("Sea level");
        let sea = ui.add(
            egui::Slider::new(&mut self.config.terrain.sea_level, 0.0..=1.0)
                .fixed_decimals(2)
                .step_by(0.01),
        );
        if sea.changed() {
            // Re-runs climate only; the heightmap is unchanged.
            self.apply_config();
        }

        ui.add_space(6.0);
        ui.label("Global temperature");
        let temperature = ui.add(
            egui::Slider::new(
                &mut self.config.climate.global_temperature_offset,
                MIN_TEMPERATURE_OFFSET..=MAX_TEMPERATURE_OFFSET,
            )
            .fixed_decimals(1)
            .step_by(0.5)
            .suffix(" °C"),
        );
        ui.horizontal(|ui| {
            ui.weak("Ice age");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(56.0);
                ui.weak("Hothouse");
            });
        });
        if temperature.changed() {
            self.apply_config();
        }

        ui.add_space(6.0);
        self.erosion_controls(ui);

        ui.add_space(6.0);
        ui.label("River threshold");
        let rivers = ui.add(
            egui::Slider::new(
                &mut self.config.hydrology.river_threshold,
                MIN_RIVER_THRESHOLD..=MAX_RIVER_THRESHOLD,
            )
            .logarithmic(true)
            .fixed_decimals(0),
        );
        if rivers.changed() {
            self.apply_config();
        }

        ui.add_space(12.0);
        ui.separator();
        ui.label("View");
        let before = (self.style, self.view);
        let selected = match self.style.and_then(|i| self.styles.get(i)) {
            Some(style) => style.name(),
            None => self.view.label(),
        };
        egui::ComboBox::from_id_salt("view")
            .width(ui.available_width())
            .height(600.0)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for (i, style) in self.styles.iter().enumerate() {
                    if ui
                        .selectable_label(self.style == Some(i), style.name())
                        .clicked()
                    {
                        self.style = Some(i);
                    }
                }
                ui.separator();
                ui.weak("Debug views");
                for view in DebugView::ALL {
                    let on = self.style.is_none() && self.view == view;
                    if ui.selectable_label(on, view.label()).clicked() {
                        self.style = None;
                        self.view = view;
                    }
                }
            });
        if (self.style, self.view) != before {
            self.texture_dirty = true;
        }
        self.readability_controls(ui);

        if self.style.is_none() && matches!(self.view, DebugView::Terrain | DebugView::Heightmap) {
            let toggle = ui
                .checkbox(&mut self.before_erosion, "Show before erosion (B)")
                .changed();
            let key = ui.input(|i| i.key_pressed(egui::Key::B)) && !ui.ctx().wants_keyboard_input();
            if key {
                self.before_erosion = !self.before_erosion;
            }
            if toggle || key {
                self.texture_dirty = true;
            }
        }

        ui.add_space(8.0);
        let debug_view = if self.style.is_none() {
            Some(self.view)
        } else {
            None
        };
        match debug_view {
            None => {}
            Some(DebugView::Habitability) => {
                for (value, colour) in render::HABITABILITY_SCALE {
                    legend_row(ui, colour, &format!("{value:.2}"));
                }
            }
            Some(DebugView::Peoples) => {
                let total: u32 = self
                    .world
                    .peoples
                    .peoples
                    .iter()
                    .map(|p| p.cells)
                    .sum::<u32>()
                    .max(1);
                for people in &self.world.peoples.peoples {
                    let label = format!(
                        "{}, {} ({:.0}%)",
                        people.name,
                        people.trait_.name(),
                        100.0 * people.cells as f32 / total as f32
                    );
                    legend_row(ui, render::people_colour(people.id), &label);
                }
                ui.weak("Grey land belongs to no people.");
            }
            Some(DebugView::Settlements) => {
                use worldgen_core::settlements::Rank;
                let list = &self.world.settlements.settlements;
                for rank in [Rank::Capital, Rank::City, Rank::Town, Rank::Village] {
                    let n = list.iter().filter(|s| s.rank == rank).count();
                    ui.label(format!("{}: {n}", rank.name()));
                }
                let flags = |f: fn(&worldgen_core::settlements::SettlementFlags) -> bool| {
                    list.iter().filter(|s| f(&s.flags)).count()
                };
                ui.weak(format!(
                    "Ports {}, river crossings {}, passes {}, oases {}",
                    flags(|f| f.port),
                    flags(|f| f.river_crossing),
                    flags(|f| f.mountain_pass),
                    flags(|f| f.oasis)
                ));
            }
            Some(DebugView::Realms) => {
                let r = &self.world.realms;
                let total: u32 = r.realms.iter().map(|x| x.cells).sum::<u32>().max(1);
                for realm in &r.realms {
                    let people = &self.world.peoples.peoples[realm.people as usize];
                    let label = format!(
                        "{} ({}, House {}, {:.0}%)",
                        realm.name,
                        people.name,
                        realm.dynasty.house,
                        100.0 * realm.cells as f32 / total as f32
                    );
                    legend_row(ui, render::realm_rgb(realm.colour), &label);
                }
                ui.weak("Grey land is unclaimed wilderness.");
            }
            Some(DebugView::Resources) => {
                for r in worldgen_core::resources::Resource::ALL {
                    let n = self
                        .world
                        .resources
                        .deposits
                        .iter()
                        .filter(|d| d.resource == r)
                        .count();
                    legend_row(
                        ui,
                        resource_colour(r),
                        &format!("{} ({n} deposits)", r.name()),
                    );
                }
            }
            Some(DebugView::Network) => {
                use worldgen_core::roads::LinkKind;
                for (kind, label) in [
                    (LinkKind::Road, "Roads"),
                    (LinkKind::River, "River links"),
                    (LinkKind::Sea, "Sea lanes"),
                ] {
                    let n = self
                        .world
                        .roads
                        .links
                        .iter()
                        .filter(|l| l.kind == kind)
                        .count();
                    legend_row(ui, link_colour(kind), &format!("{label}: {n}"));
                }
            }
            Some(DebugView::Trade) => {
                if let Some(state) = &self.state {
                    for r in worldgen_core::resources::Resource::ALL {
                        let total: f32 = state
                            .trade
                            .iter()
                            .filter(|f| f.resource == r)
                            .map(|f| f.received)
                            .sum();
                        legend_row(
                            ui,
                            resource_colour(r),
                            &format!("{} delivered: {total:.0}", r.name()),
                        );
                    }
                    let mut rich: Vec<_> = state.living_realms().collect();
                    rich.sort_by(|a, b| b.1.wealth.total_cmp(&a.1.wealth));
                    ui.add_space(6.0);
                    ui.weak("Richest realms");
                    for (_, realm) in rich.iter().take(5) {
                        ui.label(format!("{} — {:.0}", realm.name, realm.wealth));
                    }
                }
            }
            Some(DebugView::Landmarks) => {
                for (kind, label) in [
                    (
                        worldgen_core::landmarks::LandmarkKind::DragonDen,
                        "Dragon den",
                    ),
                    (
                        worldgen_core::landmarks::LandmarkKind::ElderRuin,
                        "Elder ruin",
                    ),
                    (
                        worldgen_core::landmarks::LandmarkKind::LeylineNexus,
                        "Leyline nexus",
                    ),
                    (
                        worldgen_core::landmarks::LandmarkKind::DrownedCity,
                        "Drowned city",
                    ),
                    (
                        worldgen_core::landmarks::LandmarkKind::BlightedRuin,
                        "Town lost to the Blight",
                    ),
                    (
                        worldgen_core::landmarks::LandmarkKind::FallenTown,
                        "Town lost to disaster",
                    ),
                ] {
                    legend_row(ui, render::landmark_rgb(kind), label);
                }
                legend_row(ui, render::LEYLINE_RGB, "Leyline");
                legend_row(ui, render::BLIGHT_RGB, "The Blight");
                if let Some(state) = &self.state {
                    ui.weak(format!(
                        "Blight at this year: {} leagues",
                        state.blight_extent()
                    ));
                }
                ui.weak("Hover a landmark on any map for its story.");
            }
            Some(DebugView::Disasters) => {
                for (colour, label) in [
                    (render::VOLCANO_RGB, "Volcano (has erupted)"),
                    (render::QUAKE_RGB, "Earthquake, last 30 years"),
                    (render::DROUGHT_RGB, "Drought, last 8 years"),
                    (render::HARDSHIP_RGB, "Town in hard times"),
                    (render::PLAGUE_RGB, "Town under plague"),
                    (render::NEW_RIVER_RGB, "River's new course"),
                    (render::OLD_RIVER_RGB, "Abandoned riverbed"),
                    ([0, 0, 0], "Town lost to disaster"),
                ] {
                    legend_row(ui, colour, label);
                }
            }
            Some(DebugView::Diplomacy) => {
                for (colour, label) in [
                    ([40, 160, 60], "Alliance"),
                    ([200, 30, 20], "War"),
                    ([210, 160, 30], "Trade pact"),
                    ([230, 120, 40], "Rivalry"),
                    ([120, 60, 160], "Vassal to overlord (dashed)"),
                ] {
                    legend_row(ui, colour, label);
                }
                ui.weak("Click a realm on any map for its relations, wars and rulers.");
            }
            Some(DebugView::Biomes) => {
                ui.weak("Share of land");
                for (biome, share) in self.world.biomes.coverage() {
                    let label = format!("{} {:.1}%", biome.name(), share * 100.0);
                    legend_row(ui, render::biome_colour(biome), &label);
                }
                ui.add_space(8.0);
                ui.weak("Whittaker diagram");
                whittaker_diagram(ui, &self.world);
            }
            Some(view) => match view {
                DebugView::Plates => self.plate_legend(ui),
                DebugView::ErosionChange => {
                    legend_row(ui, [220, 50, 40], "Eroded");
                    legend_row(ui, [40, 110, 230], "Deposited");
                    ui.weak(format!(
                        "Full colour at a change of {:.0}% of the height range.",
                        EROSION_CHANGE_SCALE * 100.0
                    ));
                }
                DebugView::Temperature => {
                    for (value, colour) in render::TEMPERATURE_SCALE {
                        legend_row(ui, colour, &format!("{value:.0} °C"));
                    }
                }
                DebugView::Precipitation => {
                    for (value, colour) in render::PRECIPITATION_SCALE {
                        legend_row(ui, colour, &format!("{value:.0} mm/year"));
                    }
                }
                DebugView::Wind => {
                    ui.weak("Easterly trades 0-30°, westerlies 30-60°, polar easterlies 60-90°.");
                }
                DebugView::Terrain | DebugView::Drainage if !self.before_erosion => {
                    let hy = &self.world.hydrology;
                    legend_row(
                        ui,
                        render::RIVER,
                        &format!(
                            "Rivers: {} ({} segments)",
                            hy.rivers.len(),
                            hy.segments.len()
                        ),
                    );
                    legend_row(ui, render::LAKE, &format!("Lakes: {}", hy.lakes.len()));
                    if let Some(longest) = hy
                        .rivers
                        .iter()
                        .max_by(|a, b| a.discharge.total_cmp(&b.discharge))
                    {
                        ui.weak(format!("Largest river discharge: {:.0}", longest.discharge));
                    }
                }
                _ => {}
            },
        }

        ui.add_space(12.0);
        ui.separator();
        ui.weak(format!(
            "Seed {} at {}×{}",
            self.world.config.seed, self.world.config.width, self.world.config.height
        ));
    }

    fn erosion_controls(&mut self, ui: &mut egui::Ui) {
        let e = &mut self.config.erosion;
        ui.label("Erosion droplets");
        let mut changed = ui
            .add(egui::Slider::new(&mut e.droplets, 0..=MAX_DROPLETS).logarithmic(true))
            .changed();
        egui::CollapsingHeader::new("Erosion settings").show(ui, |ui| {
            let slider = |ui: &mut egui::Ui, label: &str, value: &mut f32, max: f32| {
                ui.label(label);
                ui.add(egui::Slider::new(value, 0.0..=max).fixed_decimals(3))
                    .changed()
            };
            changed |= slider(ui, "Erosion rate", &mut e.erosion_rate, 1.0);
            changed |= slider(ui, "Deposition rate", &mut e.deposition_rate, 1.0);
            changed |= slider(ui, "Evaporation", &mut e.evaporation, 0.1);
            changed |= slider(ui, "Inertia", &mut e.inertia, 0.99);
        });
        if changed {
            self.apply_config();
        }
        if let Some(progress) = self.world.erosion_progress() {
            ui.add(
                egui::ProgressBar::new(progress)
                    .text(format!("Eroding… {:.0}%", progress * 100.0))
                    .animate(true),
            );
        }
    }

    fn plate_legend(&self, ui: &mut egui::Ui) {
        let t = &self.world.tectonics;
        let count = |kind| t.boundaries.iter().filter(|b| b.kind == kind).count();
        let continental = t
            .plates
            .iter()
            .filter(|p| p.kind == PlateKind::Continental)
            .count();

        legend_row(
            ui,
            render::plate_colour(1, PlateKind::Continental),
            &format!("Continental plates: {continental}"),
        );
        legend_row(
            ui,
            render::plate_colour(1, PlateKind::Oceanic),
            &format!("Oceanic plates: {}", t.plates.len() - continental),
        );
        legend_row(
            ui,
            render::CONVERGENT,
            &format!("Convergent: {}", count(BoundaryKind::Convergent)),
        );
        legend_row(
            ui,
            render::DIVERGENT,
            &format!("Divergent: {}", count(BoundaryKind::Divergent)),
        );
        legend_row(
            ui,
            render::TRANSFORM,
            &format!("Transform: {}", count(BoundaryKind::Transform)),
        );
        ui.weak("Arrows show each plate's drift.");
    }

    /// Redraws the image if needed, reusing the GPU texture when it exists.
    fn update_texture(&mut self, ctx: &egui::Context) {
        if !self.texture_dirty && self.texture.is_some() {
            return;
        }
        let image = self.render_view();
        // Styled maps are drawn above world resolution: smooth them when
        // scaling. Debug views show exact cells.
        let options = self.texture_options();
        match &mut self.texture {
            Some(texture) => texture.set(image, options),
            None => self.texture = Some(ctx.load_texture("view", image, options)),
        }
        self.texture_dirty = false;
    }

    /// Picks the render scale for the styled map from its size on screen:
    /// sharper once zooming has settled, coarser at once while playing or
    /// dragging so playback stays smooth.
    fn sharpen(&mut self, ctx: &egui::Context) {
        let Some((_, rect)) = self.last_map else {
            return;
        };
        if self.style.is_none() {
            self.sharpening = false;
            return;
        }
        let pixels_per_cell =
            rect.width() * ctx.pixels_per_point() / self.world.config.width.max(1) as f32;
        let busy = self.timeline.playing || ctx.input(|i| i.pointer.any_down());
        let cap = if busy {
            MAX_RENDER_SCALE.min(BUSY_RENDER_SCALE)
        } else {
            MAX_RENDER_SCALE
        };
        let want = crate::view::render_scale(pixels_per_cell, cap);
        let settled = ctx.input(|i| i.time) - self.view_changed_at > 0.35;
        if want != self.render_scale {
            if (busy && want < self.render_scale) || (settled && !busy) {
                self.render_scale = want;
                self.texture_dirty = true;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        self.sharpening = want > self.render_scale;
    }

    fn texture_options(&self) -> TextureOptions {
        if self.style.is_some() {
            // Mipmaps keep small lettering smooth when the map is shown
            // smaller than it was rendered.
            TextureOptions {
                mipmap_mode: Some(egui::TextureFilter::Linear),
                ..TextureOptions::LINEAR
            }
        } else {
            TextureOptions::NEAREST
        }
    }

    /// Wheel or pinch zooms about the pointer, dragging pans, a
    /// double-click fits the map again; `+`, `-`, `0` and the arrow keys
    /// do the same from the keyboard.
    fn navigate(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        panel: Rect,
        image: egui::Vec2,
    ) {
        let before = self.map_view;
        if let Some(pointer) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.002).exp();
            if factor != 1.0 {
                self.map_view.zoom_about(panel, image, factor, pointer);
            }
        }
        if response.dragged() {
            self.map_view.pan(panel, image, response.drag_delta());
        }
        if response.double_clicked() {
            self.map_view = MapView::default();
        }
        // Keys only when no text box has focus.
        if !ui.ctx().wants_keyboard_input() {
            let (zoom_in, zoom_out, fit, arrows) = ui.input(|i| {
                let key = |k| i.key_pressed(k);
                let held = |k| i.key_down(k) as i32 as f32;
                (
                    key(egui::Key::Plus) || key(egui::Key::Equals),
                    key(egui::Key::Minus),
                    key(egui::Key::Num0),
                    egui::vec2(
                        held(egui::Key::ArrowLeft) - held(egui::Key::ArrowRight),
                        held(egui::Key::ArrowUp) - held(egui::Key::ArrowDown),
                    ) * 600.0
                        * i.stable_dt.min(0.1),
                )
            });
            if zoom_in || zoom_out {
                let factor = if zoom_in { 1.5 } else { 1.0 / 1.5 };
                self.map_view
                    .zoom_about(panel, image, factor, panel.center());
            }
            if fit {
                self.map_view = MapView::default();
            }
            if arrows != egui::Vec2::ZERO {
                self.map_view.pan(panel, image, arrows);
                ui.ctx().request_repaint();
            }
        }
        if self.map_view != before {
            self.view_changed_at = ui.input(|i| i.time);
        }
    }

    /// F or F11 toggles full screen, Esc leaves it (unless a text box has
    /// the keys). On the web, leaving the browser's full screen some other
    /// way leaves ours too.
    fn full_screen_keys(&mut self, ctx: &egui::Context) {
        if !ctx.wants_keyboard_input() {
            let (toggle, escape) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::F) || i.key_pressed(egui::Key::F11),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            if toggle {
                self.set_full_screen(ctx, !self.full_screen);
            } else if escape && self.full_screen {
                self.set_full_screen(ctx, false);
            }
        }
        // The browser enters full screen a moment after we ask (or refuses,
        // in an iframe): only follow it out once it has actually been in.
        #[cfg(target_arch = "wasm32")]
        {
            let browser = crate::web::browser_full_screen();
            if browser {
                self.browser_was_full_screen = true;
            } else if self.browser_was_full_screen {
                self.browser_was_full_screen = false;
                self.full_screen = false;
            }
        }
    }

    /// Hides everything but the map and the timeline, and asks the window
    /// (or browser) for the whole screen.
    fn set_full_screen(&mut self, ctx: &egui::Context, on: bool) {
        self.full_screen = on;
        #[cfg(not(target_arch = "wasm32"))]
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            crate::web::request_browser_full_screen(on);
        }
    }

    /// `+`, `−` and Fit in the map's bottom-right corner.
    fn zoom_buttons(&mut self, ui: &mut egui::Ui, panel: Rect, image: egui::Vec2) {
        let size = egui::vec2(34.0, 28.0);
        let corner = panel.right_bottom() - egui::vec2(10.0, 10.0);
        let buttons = [("Fit", 1.0), ("−", 1.0 / 1.5), ("+", 1.5)];
        for (k, (label, factor)) in buttons.into_iter().enumerate() {
            let min = corner - egui::vec2((k + 1) as f32 * (size.x + 4.0), size.y);
            let rect = Rect::from_min_size(min, size);
            let hint = match label {
                "Fit" => "Show the whole map (0 or double-click)",
                "+" => "Zoom in (+ or the mouse wheel)",
                _ => "Zoom out (-)",
            };
            if ui
                .put(rect, egui::Button::new(label))
                .on_hover_text(hint)
                .clicked()
            {
                if label == "Fit" {
                    self.map_view = MapView::default();
                } else {
                    self.map_view
                        .zoom_about(panel, image, factor, panel.center());
                }
                self.view_changed_at = ui.input(|i| i.time);
            }
        }
        if self.map_view.zoom > 1.0 {
            let text = format!("{:.1}×", self.map_view.zoom);
            ui.painter().text(
                corner - egui::vec2(3.0 * (size.x + 4.0) + 8.0, size.y / 2.0),
                egui::Align2::RIGHT_CENTER,
                text,
                egui::FontId::proportional(14.0),
                Color32::from_black_alpha(200),
            );
        }
    }

    fn central_panel(&mut self, ctx: &egui::Context) {
        self.update_texture(ctx);
        // A cheap handle clone, so the panel closure doesn't hold a borrow of
        // `self.texture` while it also needs `self` mutably (for clicks).
        let texture = self.texture.clone().expect("texture was just created");

        egui::CentralPanel::default().show(ctx, |ui| {
            let panel = ui.available_rect_before_wrap();
            // The map's shape in world cells, so zoom and pan don't jump when
            // the image is re-rendered at a different resolution.
            let image = egui::vec2(
                self.world.config.width.max(1) as f32,
                self.world.config.height.max(1) as f32,
            );
            let response = ui.allocate_rect(panel, egui::Sense::click_and_drag());
            self.navigate(ui, &response, panel, image);
            let rect = self.map_view.map_rect(panel, image);
            self.last_map = Some((panel, rect));
            egui::Image::new(&texture).paint_at(ui, rect);
            if let Some(pointer) = response.hover_pos() {
                if !self.landmark_tooltip(&response, rect, pointer) {
                    self.settlement_tooltip(&response, rect, pointer);
                }
            }
            if response.clicked() {
                let pointer = response
                    .interact_pointer_pos()
                    .filter(|p| rect.contains(*p));
                if let (Some(pointer), Some(state)) = (pointer, &self.state) {
                    let w = state.width.max(1);
                    let cell = rect.width() / w as f32;
                    let (x, y) = (
                        ((pointer.x - rect.left()) / cell) as usize,
                        ((pointer.y - rect.top()) / cell) as usize,
                    );
                    if x < w && y < state.height {
                        let owner = state.owner[y * w + x];
                        self.selected_realm =
                            (owner != worldgen_core::realms::NO_REALM).then_some(owner);
                    }
                }
            }

            let debug_view = if self.style.is_none() {
                Some(self.view)
            } else {
                None
            };
            // Styled maps draw everything themselves; debug views get overlays.
            match debug_view {
                Some(DebugView::Plates) => self.draw_drift_arrows(ui.painter(), rect),
                Some(DebugView::Peoples) => self.draw_people_names(ui.painter(), rect),
                Some(DebugView::Settlements) => self.draw_settlement_markers(ui.painter(), rect),
                Some(DebugView::Realms) => self.draw_capitals(ui.painter(), rect),
                Some(DebugView::Resources) => self.draw_deposits(ui.painter(), rect),
                Some(DebugView::Network) => self.draw_network(ui.painter(), rect),
                Some(DebugView::Trade) => self.draw_trade(ui.painter(), rect),
                Some(DebugView::Diplomacy) => self.draw_diplomacy(ui.painter(), rect),
                Some(DebugView::Wind) => self.draw_wind_arrows(ui.painter(), rect),
                Some(DebugView::Terrain | DebugView::Drainage) if !self.before_erosion => {
                    self.draw_rivers(ui.painter(), rect)
                }
                _ => {}
            }
            // Corner furniture sits on the part of the map that's on screen.
            let visible = rect.intersect(panel);
            if self.style.is_some() || self.view == DebugView::HistoryRealms {
                if let Some(state) = &self.state {
                    timeline::draw_cartouche(ui.painter(), visible, state.year, &self.era);
                    if let Some(event) = self
                        .timeline
                        .selected
                        .and_then(|i| self.world.history.events.get(i))
                    {
                        timeline::draw_highlight(ui.painter(), rect, state, event);
                    }
                }
            }
            if self.style.is_none()
                && self.before_erosion
                && matches!(self.view, DebugView::Terrain | DebugView::Heightmap)
            {
                badge(ui.painter(), visible, "Before erosion");
            } else if let Some(progress) = self.world.erosion_progress() {
                badge(
                    ui.painter(),
                    visible,
                    &format!("Eroding… {:.0}%", progress * 100.0),
                );
            }
            if self.sharpening {
                badge(ui.painter(), visible, "Sharpening…");
            }
            self.zoom_buttons(ui, panel, image);
        });
    }

    fn draw_drift_arrows(&self, painter: &egui::Painter, rect: Rect) {
        let t = &self.world.tectonics;
        let to_screen = |p: [f32; 2]| {
            rect.min
                + egui::vec2(
                    p[0] / t.width as f32 * rect.width(),
                    p[1] / t.height as f32 * rect.height(),
                )
        };
        let length = rect.width() * 0.07;
        for plate in &t.plates {
            let origin = to_screen(plate.centre);
            let arrow = egui::vec2(plate.drift[0], plate.drift[1]) * length;
            painter.arrow(
                origin,
                arrow,
                Stroke::new(4.0_f32, Color32::from_black_alpha(170)),
            );
            painter.arrow(origin, arrow, Stroke::new(2.0_f32, Color32::WHITE));
            painter.circle_filled(origin, 3.5_f32, Color32::WHITE);
            painter.circle_stroke(origin, 3.5_f32, Stroke::new(1.0_f32, Color32::BLACK));
        }
    }
}

impl WorldGenApp {
    /// When the pointer is over (or right next to) a settlement, shows its
    /// name, rank, people, population and features.
    /// A landmark's name, story hook and fate so far, if the pointer is on
    /// one. Returns whether it showed.
    fn landmark_tooltip(&self, response: &egui::Response, rect: Rect, pointer: egui::Pos2) -> bool {
        use worldgen_core::history::Dragon;
        use worldgen_core::landmarks::LandmarkKind;
        let Some(state) = &self.state else {
            return false;
        };
        let w = state.width.max(1);
        let cell = rect.width() / w as f32;
        let (wx, wy) = (
            (pointer.x - rect.left()) / cell,
            (pointer.y - rect.top()) / cell,
        );
        let reach = (6.0 / cell).max(2.0);
        let nearest = state
            .landmarks
            .iter()
            .map(|l| {
                let c = l.cell as usize;
                let (dx, dy) = ((c % w) as f32 + 0.5 - wx, (c / w) as f32 + 0.5 - wy);
                (dx * dx + dy * dy, l)
            })
            .filter(|(d2, _)| *d2 <= reach * reach)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, landmark)) = nearest else {
            return false;
        };
        let realm = |r: u16| {
            state
                .realms
                .get(r as usize)
                .map_or("?", |r| r.name.as_str())
        };
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(300.0);
            ui.strong(capitalised(&landmark.name));
            ui.weak(capitalised(landmark.kind.name()));
            ui.label(&landmark.hook);
            let fate = match (landmark.kind, landmark.dragon) {
                (LandmarkKind::DragonDen, Some(Dragon::Asleep)) => {
                    Some("The dragon sleeps.".to_owned())
                }
                (LandmarkKind::DragonDen, Some(Dragon::Awake)) => {
                    Some("The dragon is awake and hunting.".to_owned())
                }
                (LandmarkKind::DragonDen, Some(Dragon::Slain)) => {
                    Some("The dragon is dead; its hoard was carried off.".to_owned())
                }
                (LandmarkKind::ElderRuin, _) => landmark
                    .discovered_by
                    .map(|r| format!("Plundered by {}.", realm(r))),
                (LandmarkKind::LeylineNexus, _) => {
                    landmark.holder.map(|r| format!("Held by {}.", realm(r)))
                }
                _ => None,
            };
            if let Some(fate) = fate {
                ui.label(egui::RichText::new(fate).italics());
            }
            if state.blight.get(landmark.cell as usize) == Some(&true) {
                ui.label(egui::RichText::new("Under the Blight.").italics());
            }
        });
        true
    }

    fn settlement_tooltip(&self, response: &egui::Response, rect: Rect, pointer: egui::Pos2) {
        let s = &self.world.settlements;
        if s.width == 0 {
            return;
        }
        let cell = rect.width() / s.width as f32;
        let (wx, wy) = (
            (pointer.x - rect.left()) / cell,
            (pointer.y - rect.top()) / cell,
        );
        // Within about 4 screen pixels or 1.5 cells, whichever is larger.
        let reach = (4.0 / cell).max(1.5);
        let nearest = s
            .settlements
            .iter()
            .map(|st| {
                let [x, y] = st.position(s.width);
                let (dx, dy) = (x as f32 + 0.5 - wx, y as f32 + 0.5 - wy);
                (dx * dx + dy * dy, st)
            })
            .filter(|(d2, _)| *d2 <= reach * reach)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
        let Some((_, settlement)) = nearest else {
            return;
        };
        let people = &self.world.peoples.peoples[settlement.people as usize];
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.strong(&settlement.name);
            ui.label(format!(
                "{} of the {} ({})",
                capitalised(settlement.rank.name()),
                people.name,
                people.trait_.name()
            ));
            ui.label(format!("Population {}", settlement.population));
            let flags = settlement.flags.describe();
            if !flags.is_empty() {
                ui.weak(capitalised(&flags));
            }
        });
    }

    fn to_screen(&self, rect: Rect, cell: u32) -> egui::Pos2 {
        let w = self.world.terrain.width.max(1);
        let scale = rect.width() / w as f32;
        rect.min
            + egui::vec2(
                (cell as usize % w) as f32 + 0.5,
                (cell as usize / w) as f32 + 0.5,
            ) * scale
    }

    fn draw_deposits(&self, painter: &egui::Painter, rect: Rect) {
        for d in &self.world.resources.deposits {
            let [r, g, b] = resource_colour(d.resource);
            let at = self.to_screen(rect, d.cell);
            painter.circle_filled(at, 2.0 + 3.0 * d.richness, Color32::from_rgb(r, g, b));
            painter.circle_stroke(
                at,
                2.0 + 3.0 * d.richness,
                Stroke::new(1.0_f32, Color32::BLACK),
            );
        }
    }

    fn draw_network(&self, painter: &egui::Painter, rect: Rect) {
        for link in &self.world.roads.links {
            let [r, g, b] = link_colour(link.kind);
            let points: Vec<egui::Pos2> = link
                .cells
                .iter()
                .map(|&c| self.to_screen(rect, c))
                .collect();
            painter.add(egui::Shape::line(
                points,
                Stroke::new(1.6_f32, Color32::from_rgb(r, g, b)),
            ));
        }
        self.draw_settlement_markers(painter, rect);
    }

    /// Lines between capitals for each relation at the slider year.
    fn draw_diplomacy(&self, painter: &egui::Painter, rect: Rect) {
        let Some(state) = &self.state else {
            return;
        };
        let capital = |r: u16| {
            let realm = &state.realms[r as usize];
            self.to_screen(rect, state.settlements[realm.capital as usize].cell)
        };
        for rel in &state.relations {
            let (a, b) = (&state.realms[rel.a as usize], &state.realms[rel.b as usize]);
            if !a.alive || !b.alive {
                continue;
            }
            let colour: Option<(Rgb, f32)> = if rel.war.is_some() {
                Some(([200, 30, 20], 3.0))
            } else if rel.alliance {
                Some(([40, 160, 60], 2.5))
            } else if rel.trade_pact {
                Some(([210, 160, 30], 2.0))
            } else if rel.rivalry.is_some() {
                Some(([230, 120, 40], 1.2))
            } else {
                None
            };
            if let Some(([r, g, bl], width)) = colour {
                painter.line_segment(
                    [capital(rel.a), capital(rel.b)],
                    Stroke::new(width, Color32::from_rgb(r, g, bl)),
                );
            }
        }
        for (id, realm) in state.living_realms() {
            if let Some(overlord) = realm.overlord {
                let stroke = Stroke::new(2.0_f32, Color32::from_rgb(120, 60, 160));
                painter.extend(egui::Shape::dashed_line(
                    &[capital(id), capital(overlord)],
                    stroke,
                    6.0,
                    4.0,
                ));
            }
        }
        for (id, _) in state.living_realms() {
            painter.circle_filled(capital(id), 4.0_f32, Color32::BLACK);
        }
    }

    /// The selected realm's ruler, standing, relations, wars and rulers.
    fn realm_window(&mut self, ctx: &egui::Context) {
        let (Some(id), Some(state)) = (self.selected_realm, &self.state) else {
            return;
        };
        let Some(realm) = state.realms.get(id as usize) else {
            return;
        };
        let names = self.names.as_ref().unwrap_or(state);
        let mut open = true;
        egui::Window::new(&realm.name)
            .id(egui::Id::new("realm_window"))
            .open(&mut open)
            .default_width(340.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(500.0)
                    .show(ui, |ui| {
                        let people = &self.world.peoples.peoples[realm.people as usize];
                        ui.label(format!(
                            "People: {} ({})",
                            people.name,
                            people.trait_.name()
                        ));
                        match &realm.ruler {
                            Some(r) => ui.label(format!(
                                "Ruler: {} of House {}, born {}",
                                r.name, r.house, r.born
                            )),
                            None => ui.label(if realm.alive {
                                "No ruler"
                            } else {
                                "This realm has fallen"
                            }),
                        };
                        ui.label(format!(
                            "Land: {} leagues   Treasure: {:.0}",
                            realm.cells, realm.wealth
                        ));
                        if let Some(o) = realm.overlord {
                            ui.label(format!("Vassal of {}", state.realms[o as usize].name));
                        }
                        let vassals: Vec<&str> = state
                            .living_realms()
                            .filter(|(_, r)| r.overlord == Some(id))
                            .map(|(_, r)| r.name.as_str())
                            .collect();
                        if !vassals.is_empty() {
                            ui.label(format!("Vassals: {}", vassals.join(", ")));
                        }

                        ui.separator();
                        ui.strong("Relations");
                        let mut relations: Vec<_> = state
                            .relations
                            .iter()
                            .filter(|r| r.a == id || r.b == id)
                            .collect();
                        relations.sort_by(|a, b| b.opinion.total_cmp(&a.opinion));
                        for r in relations {
                            let other = if r.a == id { r.b } else { r.a };
                            let mut tags = Vec::new();
                            if r.war.is_some() {
                                tags.push("at war");
                            }
                            if r.alliance {
                                tags.push("allied");
                            }
                            if r.rivalry.is_some() {
                                tags.push("rivals");
                            }
                            if r.trade_pact {
                                tags.push("trade pact");
                            }
                            if r.marriage {
                                tags.push("royal marriage");
                            }
                            ui.label(format!(
                                "{}: {:+.0} {}",
                                state.realms[other as usize].name,
                                r.opinion,
                                tags.join(", ")
                            ));
                        }

                        ui.separator();
                        ui.strong("Wars");
                        for w in state
                            .wars
                            .iter()
                            .filter(|w| w.attackers.contains(&id) || w.defenders.contains(&id))
                        {
                            let enemy = if w.attackers.contains(&id) {
                                w.defender
                            } else {
                                w.attacker
                            };
                            let end = w.ended.map_or("ongoing".to_owned(), |y| y.to_string());
                            ui.label(format!(
                                "{}–{}: against {}",
                                w.started, end, names.realms[enemy as usize].name
                            ));
                        }

                        ui.separator();
                        ui.strong("Rulers");
                        for e in self
                            .world
                            .history
                            .events
                            .iter()
                            .take_while(|e| e.year <= state.year)
                        {
                            use worldgen_core::history::EventKind;
                            match &e.kind {
                                EventKind::RealmFounded { realm, ruler, .. }
                                | EventKind::RulerSucceeded { realm, ruler, .. }
                                    if *realm == id =>
                                {
                                    ui.label(format!(
                                        "{}  {} of House {}",
                                        e.year, ruler.name, ruler.house
                                    ));
                                }
                                EventKind::RealmSplit {
                                    new_realm, ruler, ..
                                } if *new_realm == id => {
                                    ui.label(format!(
                                        "{}  {} of House {} (founder)",
                                        e.year, ruler.name, ruler.house
                                    ));
                                }
                                _ => {}
                            }
                        }
                    });
            });
        if !open {
            self.selected_realm = None;
        }
    }

    fn draw_trade(&self, painter: &egui::Painter, rect: Rect) {
        let Some(state) = &self.state else {
            return;
        };
        for flow in &state.trade {
            let (Some(a), Some(b)) = (
                state.settlements.get(flow.from as usize),
                state.settlements.get(flow.to as usize),
            ) else {
                continue;
            };
            let [r, g, bl] = resource_colour(flow.resource);
            let width = (0.6 + flow.received.sqrt() * 0.6).min(8.0);
            painter.line_segment(
                [self.to_screen(rect, a.cell), self.to_screen(rect, b.cell)],
                Stroke::new(width, Color32::from_rgba_unmultiplied(r, g, bl, 200)),
            );
        }
    }

    /// Each realm's capital with the realm's name.
    fn draw_capitals(&self, painter: &egui::Painter, rect: Rect) {
        let s = &self.world.settlements;
        let scale = rect.width() / s.width.max(1) as f32;
        for realm in &self.world.realms.realms {
            let capital = &s.settlements[realm.capital as usize];
            let [x, y] = capital.position(s.width);
            let at = rect.min + egui::vec2(x as f32 + 0.5, y as f32 + 0.5) * scale;
            painter.circle_filled(at, 5.0_f32, Color32::BLACK);
            painter.circle_filled(at, 3.0_f32, Color32::WHITE);
            painter.text(
                at + egui::vec2(0.0, -8.0),
                egui::Align2::CENTER_BOTTOM,
                &realm.name,
                egui::FontId::proportional(13.0),
                Color32::BLACK,
            );
        }
    }

    /// Settlements as rank-sized dots; capitals labelled.
    fn draw_settlement_markers(&self, painter: &egui::Painter, rect: Rect) {
        use worldgen_core::settlements::Rank;
        let s = &self.world.settlements;
        let scale = rect.width() / s.width.max(1) as f32;
        for settlement in &s.settlements {
            let [x, y] = settlement.position(s.width);
            let at = rect.min + egui::vec2(x as f32 + 0.5, y as f32 + 0.5) * scale;
            let radius = match settlement.rank {
                Rank::Capital => 5.0,
                Rank::City => 3.5,
                Rank::Town => 2.5,
                Rank::Village => 1.6,
            };
            painter.circle_filled(at, radius + 1.0, Color32::BLACK);
            painter.circle_filled(at, radius, Color32::WHITE);
            if settlement.rank == Rank::Capital {
                painter.text(
                    at + egui::vec2(0.0, -8.0),
                    egui::Align2::CENTER_BOTTOM,
                    &settlement.name,
                    egui::FontId::proportional(13.0),
                    Color32::BLACK,
                );
            }
        }
    }

    /// Each people's name at its origin, with a marker.
    fn draw_people_names(&self, painter: &egui::Painter, rect: Rect) {
        let p = &self.world.peoples;
        let scale = rect.width() / p.width.max(1) as f32;
        for people in &p.peoples {
            let (x, y) = (people.origin % p.width, people.origin / p.width);
            let at = rect.min + egui::vec2(x as f32 + 0.5, y as f32 + 0.5) * scale;
            painter.circle_filled(at, 4.0_f32, Color32::BLACK);
            painter.circle_filled(at, 2.5_f32, Color32::WHITE);
            painter.text(
                at + egui::vec2(0.0, -8.0),
                egui::Align2::CENTER_BOTTOM,
                &people.name,
                egui::FontId::proportional(14.0),
                Color32::BLACK,
            );
        }
    }

    /// Rivers from the hydrology polylines, wider with more discharge.
    fn draw_rivers(&self, painter: &egui::Painter, rect: Rect) {
        let hy = &self.world.hydrology;
        if hy.width == 0 {
            return;
        }
        let scale = rect.width() / hy.width as f32;
        let threshold = self.world.config.hydrology.river_threshold.max(1e-3);
        let colour = Color32::from_rgb(render::RIVER[0], render::RIVER[1], render::RIVER[2]);
        let to_screen = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]) * scale;
        for segment in &hy.segments {
            for (pair, q) in segment.points.windows(2).zip(&segment.discharge[1..]) {
                let width = (0.35 + 0.45 * (q / threshold).sqrt()).min(3.5) * scale;
                painter.line_segment(
                    [to_screen(pair[0]), to_screen(pair[1])],
                    Stroke::new(width.max(0.8), colour),
                );
            }
        }
    }

    fn draw_wind_arrows(&self, painter: &egui::Painter, rect: Rect) {
        let c = &self.world.climate;
        if c.width == 0 || c.height == 0 {
            return;
        }
        // About 20 arrows across, whatever the map size.
        let spacing = (c.width / 20).max(1);
        let cell = rect.width() / c.width as f32 * spacing as f32;
        let length = cell * 0.8;
        for y in (spacing / 2..c.height).step_by(spacing) {
            for x in (spacing / 2..c.width).step_by(spacing) {
                let [u, v] = c.wind[y * c.width + x];
                let centre = rect.min
                    + egui::vec2(
                        (x as f32 + 0.5) / c.width as f32 * rect.width(),
                        (y as f32 + 0.5) / c.height as f32 * rect.height(),
                    );
                let dir = egui::vec2(u, v);
                if dir.length() < 0.05 {
                    painter.circle_filled(centre, 1.5_f32, Color32::from_gray(30));
                    continue;
                }
                let arrow = dir.normalized() * length * dir.length().min(1.0);
                let origin = centre - arrow * 0.5;
                painter.arrow(origin, arrow, Stroke::new(1.5_f32, Color32::from_gray(25)));
            }
        }
    }
}

/// Temperature (x) against precipitation (y), shaded by the classification
/// regions, with a fixed sample of land cells as dots in their biome colour.
/// Shows at a glance whether a world's climate spread is believable.
fn whittaker_diagram(ui: &mut egui::Ui, world: &World) {
    const T_RANGE: (f32, f32) = (-20.0, 32.0);
    const P_MAX: f32 = 4000.0;
    const SAMPLES: usize = 2000;

    let width = ui.available_width().min(220.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, width * 0.75), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let to_screen = |t: f32, p: f32| {
        let u = (t - T_RANGE.0) / (T_RANGE.1 - T_RANGE.0);
        let v = (p / P_MAX).clamp(0.0, 1.0);
        egui::pos2(
            rect.left() + u * rect.width(),
            rect.bottom() - v * rect.height(),
        )
    };

    // Regions: classify a grid of (temperature, precipitation) at sea level.
    const STEPS: usize = 40;
    for i in 0..STEPS {
        for j in 0..STEPS {
            let t0 = T_RANGE.0 + (T_RANGE.1 - T_RANGE.0) * i as f32 / STEPS as f32;
            let t1 = T_RANGE.0 + (T_RANGE.1 - T_RANGE.0) * (i + 1) as f32 / STEPS as f32;
            let p0 = P_MAX * j as f32 / STEPS as f32;
            let p1 = P_MAX * (j + 1) as f32 / STEPS as f32;
            let biome = worldgen_core::biome::classify((t0 + t1) / 2.0, (p0 + p1) / 2.0, 0.0);
            let [r, g, b] = render::biome_colour(biome);
            let cell = Rect::from_two_pos(to_screen(t0, p0), to_screen(t1, p1));
            painter.rect_filled(cell, 0.0, Color32::from_rgb(r, g, b).gamma_multiply(0.45));
        }
    }

    // A deterministic sample of land cells: every k-th one in index order.
    let land: Vec<usize> = (0..world.biomes.biome.len())
        .filter(|&i| !world.biomes.biome[i].is_water())
        .collect();
    let stride = (land.len() / SAMPLES).max(1);
    for &i in land.iter().step_by(stride) {
        let [r, g, b] = render::biome_colour(world.biomes.biome[i]);
        let pos = to_screen(world.climate.temperature[i], world.climate.precipitation[i]);
        painter.circle_filled(pos, 1.6_f32, Color32::from_rgb(r, g, b));
    }

    painter.rect_stroke(
        rect,
        0.0_f32,
        Stroke::new(1.0_f32, Color32::GRAY),
        egui::StrokeKind::Inside,
    );
    let small = egui::FontId::proportional(10.0);
    let text = ui.visuals().weak_text_color();
    painter.text(
        rect.left_bottom() + egui::vec2(2.0, -2.0),
        egui::Align2::LEFT_BOTTOM,
        "-20 °C",
        small.clone(),
        text,
    );
    painter.text(
        rect.right_bottom() + egui::vec2(-2.0, -2.0),
        egui::Align2::RIGHT_BOTTOM,
        "32 °C",
        small.clone(),
        text,
    );
    painter.text(
        rect.left_top() + egui::vec2(2.0, 2.0),
        egui::Align2::LEFT_TOP,
        "4000 mm",
        small,
        text,
    );
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

fn resource_colour(r: worldgen_core::resources::Resource) -> Rgb {
    use worldgen_core::resources::Resource;
    match r {
        Resource::Ore => [120, 120, 135],
        Resource::Timber => [40, 120, 50],
        Resource::Grain => [230, 190, 60],
        Resource::Salt => [240, 240, 240],
        Resource::Gems => [190, 60, 200],
    }
}

fn link_colour(kind: worldgen_core::roads::LinkKind) -> Rgb {
    use worldgen_core::roads::LinkKind;
    match kind {
        LinkKind::Road => [150, 90, 40],
        LinkKind::River => [40, 110, 200],
        LinkKind::Sea => [20, 60, 140],
    }
}

/// The name of the age years are counted in: a word from the language of
/// the people with the largest homeland.
fn world_name(world: &World) -> String {
    worldgen_core::chronicle::world_name(world)
}

fn era_name(world: &World) -> String {
    world
        .peoples
        .peoples
        .iter()
        .max_by(|a, b| a.cells.cmp(&b.cells).then(b.id.cmp(&a.id)))
        .map(|p| p.language.place_name(900_000))
        .unwrap_or_else(|| "Kings".to_owned())
}

/// A small label in the top-left corner of the map.
fn badge(painter: &egui::Painter, rect: Rect, text: &str) {
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(14.0),
        Color32::WHITE,
    );
    let pos = rect.min + egui::vec2(10.0, 10.0);
    let bg = Rect::from_min_size(pos, galley.size()).expand(6.0);
    painter.rect_filled(bg, 4.0_f32, Color32::from_black_alpha(170));
    painter.galley(pos, galley, Color32::WHITE);
}

fn legend_row(ui: &mut egui::Ui, colour: Rgb, label: &str) {
    ui.horizontal(|ui| {
        let (swatch, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        ui.painter().rect_filled(
            swatch,
            2.0_f32,
            Color32::from_rgb(colour[0], colour[1], colour[2]),
        );
        ui.painter().rect_stroke(
            swatch,
            2.0_f32,
            Stroke::new(1.0_f32, Color32::GRAY),
            egui::StrokeKind::Inside,
        );
        ui.label(label);
    });
}

impl eframe::App for WorldGenApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(config) = self.setup.show(ctx) {
            self.seed_text = config.seed.to_string();
            self.seed_error = None;
            self.notice = None;
            self.config = config;
            self.apply_config();
        }
        // Keep the web address bar pointing at this world, but not on every
        // frame of a slider drag.
        let dragging = ctx.input(|i| i.pointer.any_down());
        if !dragging && self.linked_config.as_ref() != Some(&self.config) {
            link::show_in_address_bar(&self.config);
            self.linked_config = Some(self.config.clone());
        }
        self.advance_pipeline(ctx);
        self.full_screen_keys(ctx);
        if self.show_controls && !self.full_screen {
            self.side_panel(ctx);
        }
        let years = self.world.history.years;
        let progress = self.world.history_progress();
        let mut year_changed = self.timeline.tick(ctx, years);
        let mut toggle_full_screen = false;
        let (controls, feed, full) = (
            &mut self.show_controls,
            &mut self.show_feed,
            self.full_screen,
        );
        year_changed |= self
            .timeline
            .show_bar(ctx, &self.world.history, progress, |ui| {
                let label = if full {
                    "Exit full screen"
                } else {
                    "Full screen"
                };
                toggle_full_screen = ui
                    .button(label)
                    .on_hover_text("Map only (F or F11; Esc leaves)")
                    .clicked();
                if !full {
                    ui.toggle_value(feed, "Events");
                    ui.toggle_value(controls, "Controls");
                }
            });
        if toggle_full_screen {
            self.set_full_screen(ctx, !self.full_screen);
        }
        if self.history_ready() && self.show_feed && !self.full_screen {
            if self.names.is_none() {
                self.ensure_state();
            }
            if let Some(names) = &self.names {
                year_changed |= self.timeline.show_feed(ctx, &self.world.history, names);
            }
        }
        let yearly = matches!(
            self.view,
            DebugView::HistoryRealms
                | DebugView::Trade
                | DebugView::Diplomacy
                | DebugView::Landmarks
                | DebugView::Disasters
        );
        if year_changed && (self.style.is_some() || yearly) {
            self.texture_dirty = true;
        }
        self.sharpen(ctx);
        self.central_panel(ctx);
        self.realm_window(ctx);
        if self.history_ready() {
            self.chronicle.show(ctx, &self.world, self.timeline.year);
            if self.era.is_empty() {
                self.era = era_name(&self.world);
            }
            let title = world_name(&self.world);
            self.timelapse.show(ctx, &self.world, &title, &self.era);
        }
    }
}
