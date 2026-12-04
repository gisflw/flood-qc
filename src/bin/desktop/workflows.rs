use super::{layout::Form, text};
use chrono::NaiveDateTime;
use eframe::egui;
use mgb_ops::analysis::ReviewVariable;
use mgb_ops::app::{
    AcquisitionKind, AcquisitionReport, AcquisitionRequest, AutomationControl, AutomationJobStatus,
    BulletinPreview, BulletinRequest, CanonicalForcingKind, HydrographReport, ObservationEdit,
    ObservationReviewReport, ObservationReviewRequest, OperationControl, ReviewWindow,
    RunParameters, SpatialObservationQcReport,
};
use mgb_ops::store::{GridFrame, IdwSettings, ObservationSelection, ReplacementKind};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Intake {
    #[default]
    Observations,
    Inventory,
    Forecast,
    Reservoirs,
    Wind,
}

impl Intake {
    fn label(self, pt: bool) -> String {
        match self {
            Self::Observations => text(pt, "Observations", "Observações"),
            Self::Inventory => text(pt, "Station inventory", "Inventário de estações"),
            Self::Forecast => text(pt, "Forecast grid", "Grade de previsão"),
            Self::Reservoirs => text(pt, "Reservoir schedules", "Programação de reservatórios"),
            Self::Wind => text(pt, "Wind", "Vento"),
        }
    }
}

#[derive(Clone)]
pub enum Task {
    PruneHistory(String, bool),
    Acquire(AcquisitionRequest, AcquisitionKind),
    ImportAnaCsv(AcquisitionRequest, PathBuf),
    Init(PathBuf, String),
    ObservationBatch(PathBuf, PathBuf),
    Inventory(PathBuf, PathBuf),
    Forecast(PathBuf, mgb_ops::store::CanonicalForecastMetadata),
    Forcing(PathBuf, PathBuf, CanonicalForcingKind),
    LoadEdits,
    SaveEdits(Vec<ObservationEdit>),
    Availability(ObservationReviewRequest),
    Spatial(ObservationReviewRequest, Option<String>, IdwSettings),
    Export(PathBuf, Option<PathBuf>, PathBuf),
    Import(PathBuf, PathBuf),
    Regenerate(PathBuf, PathBuf),
    Analyze(PathBuf, Option<PathBuf>),
    Report(BulletinRequest, bool),
    ReturnPeriod(PathBuf),
    Automation(AutomationTask),
}

#[derive(Clone)]
pub enum AutomationTask {
    Load(PathBuf),
    Save(PathBuf, String),
    Status,
    Serve(PathBuf),
    RunNow(PathBuf, String),
    Email {
        config: PathBuf,
        subject: String,
        body: String,
        attachment: PathBuf,
    },
}

pub enum Output {
    PruneHistory(mgb_ops::store::HistoryPruneReport),
    Notice(String),
    Acquisition(Box<AcquisitionReport>),
    Edits(Vec<ObservationEdit>),
    Availability(ObservationReviewReport),
    Spatial(SpatialObservationQcReport),
    Analysis(HydrographReport),
    Bulletin(BulletinPreview),
    JobConfiguration(String),
    Jobs(Vec<AutomationJobStatus>),
}

pub fn json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_reader(file).map_err(|e| e.to_string())
}

fn workspace_path(workspace: &Path, path: &Path) -> PathBuf {
    workspace.join(path)
}

impl Task {
    pub fn needs_automation_control(&self) -> bool {
        matches!(
            self,
            Self::Automation(AutomationTask::Serve(_) | AutomationTask::RunNow(_, _))
        )
    }

    pub fn run(
        self,
        workspace: &Path,
        control: &OperationControl,
        automation: Option<&AutomationControl>,
    ) -> Result<Output, String> {
        use mgb_ops::store::ObservationStore;
        let resolve = |path: &Path| workspace_path(workspace, path);
        let notice = match self {
            Self::PruneHistory(before, apply) => {
                return mgb_ops::app::prune_workspace_history(workspace, &before, apply)
                    .map(Output::PruneHistory);
            }
            Self::Acquire(request, kind) => {
                return mgb_ops::app::acquire_inputs(&request, kind, control)
                    .map(|report| Output::Acquisition(Box::new(report)));
            }
            Self::ImportAnaCsv(request, path) => {
                return mgb_ops::app::import_ana_csv(&request, &[path], control)
                    .map(|report| Output::Acquisition(Box::new(report)));
            }
            Self::Init(path, zone) => {
                let path = resolve(&path);
                if path == mgb_ops::app::observation_assets(workspace) {
                    mgb_ops::app::initialize_workspace(workspace)?;
                } else {
                    ObservationStore::create(&path, &zone).map_err(|e| e.to_string())?;
                }
                path.display().to_string()
            }
            Self::ObservationBatch(database, source) => {
                let batch: mgb_ops::store::ObservationBatch = json(&resolve(&source))?;
                ObservationStore::open_writable(&resolve(&database))
                    .and_then(|mut db| db.ingest_batch(&batch))
                    .map_err(|e| e.to_string())?;
                resolve(&database).display().to_string()
            }
            Self::Inventory(database, source) => {
                let stations: Vec<mgb_ops::store::Station> = json(&resolve(&source))?;
                ObservationStore::open_writable(&resolve(&database))
                    .and_then(|mut db| db.update_station_inventory(&stations))
                    .map_err(|e| e.to_string())?;
                resolve(&database).display().to_string()
            }
            Self::Forecast(source, metadata) => {
                mgb_ops::app::import_workspace_forecast(workspace, source, metadata)?
                    .native_artifact
                    .display()
                    .to_string()
            }
            Self::Forcing(source, destination, kind) => {
                let path = resolve(&destination);
                mgb_ops::app::save_canonical_forcing(&resolve(&source), &path, kind)?;
                path.display().to_string()
            }
            Self::LoadEdits => {
                return mgb_ops::app::workspace_observation_edits(workspace).map(Output::Edits);
            }
            Self::SaveEdits(edits) => {
                let count = mgb_ops::app::save_workspace_observation_edits(workspace, edits)?;
                format!("Saved {count} observation edits")
            }
            Self::Availability(mut request) => {
                request.database = resolve(&request.database);
                request.replacement_ids = ObservationStore::open_read_only(&request.database)
                    .and_then(|store| store.replacement_choices())
                    .map_err(|error| error.to_string())?;
                return mgb_ops::app::review_observations(&request)
                    .map(Output::Availability)
                    .map_err(|e| e.to_string());
            }
            Self::Spatial(mut request, station, idw) => {
                request.database = resolve(&request.database);
                request.replacement_ids = ObservationStore::open_read_only(&request.database)
                    .and_then(|store| store.replacement_choices())
                    .map_err(|error| error.to_string())?;
                return mgb_ops::app::spatial_observation_qc(&request, station.as_deref(), &idw)
                    .map(Output::Spatial)
                    .map_err(|e| e.to_string());
            }
            Self::Export(run, preparation, destination) => {
                let preparation = preparation.as_deref().map(resolve);
                mgb_ops::app::export_run(&run, preparation.as_deref(), &resolve(&destination))?
                    .root
                    .display()
                    .to_string()
            }
            Self::Import(bundle, destination) => {
                mgb_ops::app::import_run_to(workspace, &resolve(&bundle), &resolve(&destination))?
                    .root
                    .display()
                    .to_string()
            }
            Self::Regenerate(bundle, engine) => mgb_ops::app::regenerate_run(
                workspace,
                &resolve(&bundle),
                &resolve(&engine),
                control,
            )
            .map_err(|e| e.to_string())?
            .run_root
            .display()
            .to_string(),
            Self::Analyze(path, output) => {
                let request = json(&resolve(&path))?;
                let report = mgb_ops::app::analyze_hydrograph(&request)?;
                if let Some(path) = output {
                    mgb_ops::app::export_hydrograph(&report, &resolve(&path))?;
                }
                return Ok(Output::Analysis(report));
            }
            Self::Report(mut request, export) => {
                request.observations = resolve(&request.observations);
                request.geometry = resolve(&request.geometry);
                request.map_geometry = request.map_geometry.as_deref().map(resolve);
                request.profile = resolve(&request.profile);
                request.output = resolve(&request.output);
                if export {
                    mgb_ops::app::generate_bulletin(&request)?
                        .output
                        .display()
                        .to_string()
                } else {
                    return mgb_ops::app::preview_bulletin(&request).map(Output::Bulletin);
                }
            }
            Self::ReturnPeriod(path) => {
                mgb_ops::app::export_return_period(&json(&resolve(&path))?)?
                    .destination
                    .display()
                    .to_string()
            }
            Self::Automation(task) => return task.run(workspace, automation),
        };
        Ok(Output::Notice(notice))
    }
}

impl AutomationTask {
    fn run(self, workspace: &Path, control: Option<&AutomationControl>) -> Result<Output, String> {
        use mgb_ops::app::{
            automation_status, publish_automation_artifacts, read_automation_config,
            run_automation, run_automation_now, save_automation_config, send_automation_email,
        };
        match self {
            Self::Load(path) => std::fs::read_to_string(workspace.join(path))
                .map(Output::JobConfiguration)
                .map_err(|e| e.to_string()),
            Self::Save(path, text) => {
                save_automation_config(workspace, &path, &text)?;
                Ok(Output::Notice(workspace.join(path).display().to_string()))
            }
            Self::Status => automation_status(workspace).map(Output::Jobs),
            Self::Serve(path) => {
                let config = read_automation_config(workspace, &path)?;
                run_automation(
                    workspace,
                    &config,
                    control.ok_or("Missing scheduler control")?,
                    publish_automation_artifacts,
                )?;
                automation_status(workspace).map(Output::Jobs)
            }
            Self::RunNow(path, job) => {
                let config = read_automation_config(workspace, &path)?;
                let status = run_automation_now(
                    workspace,
                    &config,
                    &job,
                    control.ok_or("Missing scheduler control")?,
                    publish_automation_artifacts,
                )?;
                Ok(Output::Jobs(vec![status]))
            }
            Self::Email {
                config,
                subject,
                body,
                attachment,
            } => {
                let config = read_automation_config(workspace, &config)?;
                let smtp = config
                    .smtp
                    .as_ref()
                    .ok_or("Automation configuration requires [smtp]")?;
                let attachments: Vec<_> = (!attachment.as_os_str().is_empty())
                    .then_some(attachment)
                    .into_iter()
                    .collect();
                send_automation_email(workspace, smtp, &subject, &body, &attachments)?;
                Ok(Output::Notice(String::new()))
            }
        }
    }
}

#[derive(Default)]
pub struct Forms {
    prune_before: String,
    prune_preview: Option<mgb_ops::store::HistoryPruneReport>,
    acquisition_reference: String,
    acquisition_csv: PathBuf,
    intake: Intake,
    forecast_provider: String,
    forecast_model: String,
    forecast_product: String,
    forecast_cycle: String,
    input: PathBuf,
    destination: PathBuf,
    database: PathBuf,
    station_id: String,
    end: String,
    variable: Option<ReviewVariable>,
    monthly: bool,
    review_edits: Option<Vec<EditRow>>,
    bundle: PathBuf,
    import_parent: PathBuf,
    import_name: String,
    export: PathBuf,
    preparation: PathBuf,
    engine: PathBuf,
    preview: Option<Output>,
    notice: String,
    forcing_text: String,
    selection_notice: String,
    analysis_request: PathBuf,
    analysis_output: PathBuf,
    analysis: Option<HydrographReport>,
    bulletin_profile: PathBuf,
    bulletin_geometry: PathBuf,
    bulletin_map: PathBuf,
    bulletin_output: PathBuf,
    bulletin_scenario: String,
    bulletin: Option<BulletinPreview>,
    bulletin_textures: Vec<egui::TextureHandle>,
    gis_request: PathBuf,
    job_path: PathBuf,
    job_text: String,
    job_id: String,
    jobs: Vec<AutomationJobStatus>,
    email_subject: String,
    email_body: String,
    email_attachment: PathBuf,
}

pub fn path_field(
    ui: &mut egui::Ui,
    purpose: &str,
    label: String,
    path: &mut PathBuf,
    directory: bool,
    pt: bool,
) {
    ui.label(label);
    ui.horizontal_wrapped(|ui| {
        let mut value = path.display().to_string();
        if ui.text_edit_singleline(&mut value).changed() {
            *path = value.into();
        }
        if ui.button(text(pt, "Browse…", "Procurar…")).clicked() {
            let selected = if directory {
                super::dialogs::folder(ui.ctx(), purpose, path)
            } else {
                super::dialogs::file(ui.ctx(), purpose, path, "", &[])
            };
            if let Some(selected) = selected {
                *path = selected;
            }
        }
    });
}

fn optional_path(
    ui: &mut egui::Ui,
    purpose: &str,
    label: String,
    target: &mut Option<PathBuf>,
    directory: bool,
    pt: bool,
) {
    let mut path = target.clone().unwrap_or_default();
    path_field(ui, purpose, label, &mut path, directory, pt);
    *target = (!path.as_os_str().is_empty()).then_some(path);
}

impl Forms {
    pub fn acquisition(&mut self, ui: &mut egui::Ui, pt: bool, workspace: &Path) -> Option<Task> {
        ui.heading(Form::Acquisition.label(pt));
        ui.label(text(
            pt,
            "Reference hour (current if blank)",
            "Hora de referência (atual se vazia)",
        ));
        ui.add(
            egui::TextEdit::singleline(&mut self.acquisition_reference)
                .hint_text("YYYY-MM-DDTHH:00:00"),
        );
        let request = AcquisitionRequest {
            workspace: workspace.to_path_buf(),
            reference_time: (!self.acquisition_reference.trim().is_empty())
                .then(|| self.acquisition_reference.trim().to_owned()),
        };
        let mut task = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button(text(pt, "Update ANA", "Atualizar ANA")).clicked() {
                task = Some(Task::Acquire(
                    request.clone(),
                    AcquisitionKind::Observations,
                ));
            }
            if ui
                .button(text(pt, "Update forecasts", "Atualizar previsões"))
                .clicked()
            {
                task = Some(Task::Acquire(request.clone(), AcquisitionKind::Forecasts));
            }
        });
        path_field(
            ui,
            "acquisition-csv",
            text(pt, "Saved ANA CSV", "CSV ANA salvo"),
            &mut self.acquisition_csv,
            false,
            pt,
        );
        if ui
            .add_enabled(
                !self.acquisition_csv.as_os_str().is_empty(),
                egui::Button::new(text(pt, "Import ANA CSV", "Importar CSV ANA")),
            )
            .clicked()
        {
            task = Some(Task::ImportAnaCsv(request, self.acquisition_csv.clone()));
        }
        task
    }

    pub fn receive(&mut self, response: Output, context: &egui::Context) {
        match response {
            Output::PruneHistory(report) => {
                self.prune_preview = Some(report);
            }
            Output::Edits(rows) => {
                self.review_edits = Some(rows.into_iter().map(EditRow::from).collect());
            }
            Output::Notice(text) => {
                self.notice = text;
            }
            Output::Analysis(report) => {
                self.analysis = Some(report);
            }
            Output::Bulletin(report) => {
                match report
                    .content
                    .figures
                    .iter()
                    .map(|figure| {
                        png_image(&figure.png).map(|image| {
                            context.load_texture(
                                &figure.filename,
                                image,
                                egui::TextureOptions::LINEAR,
                            )
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()
                {
                    Ok(images) => self.bulletin_textures = images,
                    Err(error) => {
                        self.notice = error;
                        self.bulletin_textures.clear();
                    }
                }
                self.bulletin = Some(report);
            }
            Output::Jobs(jobs) => {
                self.jobs = jobs;
            }
            Output::JobConfiguration(text) => {
                self.job_text = text;
            }
            preview => {
                self.preview = Some(preview);
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        form: Form,
        pt: bool,
        project: &super::data::Project,
        run: Option<&mgb_ops::app::RunSummary>,
    ) -> Result<Option<Task>, String> {
        ui.heading(form.label(pt));
        if self.database.as_os_str().is_empty() {
            self.database = mgb_ops::app::observation_assets(&project.workspace);
        }
        let task = match form {
            Form::Intake => self.intake(ui, pt, &project.time_zone),
            Form::Review => self.review(ui, pt, project)?,
            Form::RunBundle => self.share(
                ui,
                pt,
                &project.time_zone,
                run.map(|run| run.root.as_path()),
            ),
            Form::Analysis => self.analysis(ui, pt),
            Form::Bulletin => self.bulletin(ui, pt, project, run),
            Form::Automation => self.automation(ui, pt),
            _ => None,
        };
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
        if form == Form::Review {
            self.show_preview(ui, pt);
        }
        Ok(task)
    }

    fn analysis(&mut self, ui: &mut egui::Ui, pt: bool) -> Option<Task> {
        path_field(
            ui,
            "analysis-request",
            text(
                pt,
                "Hydrograph request JSON",
                "Solicitação de hidrograma JSON",
            ),
            &mut self.analysis_request,
            false,
            pt,
        );
        destination(
            ui,
            text(
                pt,
                "CSV or PNG output (optional)",
                "Saída CSV ou PNG (opcional)",
            ),
            &mut self.analysis_output,
        );
        if ui
            .button(text(
                pt,
                "Analyze selected series",
                "Analisar séries selecionadas",
            ))
            .clicked()
        {
            let output = (!self.analysis_output.as_os_str().is_empty())
                .then(|| self.analysis_output.clone());
            return Some(Task::Analyze(self.analysis_request.clone(), output));
        }
        if let Some(report) = &self.analysis {
            hydrograph(ui, report);
            for curve in &report.curves {
                let label = [
                    curve.run_id.as_deref(),
                    curve.scenario_id.as_deref(),
                    Some(curve.variable.as_str()),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                let peak = curve
                    .peak
                    .as_ref()
                    .map(|point| format!("{} · {:.2} {}", point.timestamp, point.value, curve.unit))
                    .unwrap_or_else(|| "—".into());
                ui.label(format!("{label} · {peak}"));
            }
            for finding in &report.findings {
                ui.label(&finding.message);
            }
        }
        None
    }

    fn bulletin(
        &mut self,
        ui: &mut egui::Ui,
        pt: bool,
        project: &super::data::Project,
        run: Option<&mgb_ops::app::RunSummary>,
    ) -> Option<Task> {
        if let Some(run) = run {
            ui.label(run.root.display().to_string());
            if !run.scenarios.contains(&self.bulletin_scenario) {
                self.bulletin_scenario = run.scenarios.first().cloned().unwrap_or_default();
            }
            egui::ComboBox::from_id_salt("bulletin-scenario")
                .selected_text(&self.bulletin_scenario)
                .show_ui(ui, |ui| {
                    for scenario in &run.scenarios {
                        ui.selectable_value(
                            &mut self.bulletin_scenario,
                            scenario.clone(),
                            scenario,
                        );
                    }
                });
            path_field(
                ui,
                "bulletin-profile",
                text(
                    pt,
                    "Regional bulletin profile",
                    "Perfil do boletim regional",
                ),
                &mut self.bulletin_profile,
                false,
                pt,
            );
            path_field(
                ui,
                "database",
                text(pt, "Observation assets", "Dados observados"),
                &mut self.database,
                true,
                pt,
            );
            if self.bulletin_geometry.as_os_str().is_empty() {
                self.bulletin_geometry = baseline_geometry(project);
            }
            path_field(
                ui,
                "bulletin-geometry",
                text(pt, "MINI topology", "Topologia MINI"),
                &mut self.bulletin_geometry,
                false,
                pt,
            );
            path_field(
                ui,
                "bulletin-map",
                text(
                    pt,
                    "Catchment geometry (optional)",
                    "Geometria das bacias (opcional)",
                ),
                &mut self.bulletin_map,
                false,
                pt,
            );
            destination(
                ui,
                text(pt, "New bulletin directory", "Novo diretório do boletim"),
                &mut self.bulletin_output,
            );
            let preview = ui
                .button(text(pt, "Preview bulletin", "Prévia do boletim"))
                .clicked();
            let export = ui
                .button(text(pt, "Export bulletin", "Exportar boletim"))
                .clicked();
            if preview || export {
                return Some(Task::Report(
                    BulletinRequest {
                        trial: run.root.clone(),
                        scenario_id: self.bulletin_scenario.clone(),
                        observations: self.database.clone(),
                        geometry: self.bulletin_geometry.clone(),
                        map_geometry: (!self.bulletin_map.as_os_str().is_empty())
                            .then(|| self.bulletin_map.clone()),
                        profile: self.bulletin_profile.clone(),
                        output: self.bulletin_output.clone(),
                    },
                    export,
                ));
            }
        } else {
            ui.label(text(
                pt,
                "Select a retained run",
                "Selecione uma execução retida",
            ));
        }
        if let Some(report) = &self.bulletin {
            ui.separator();
            ui.heading(&report.content.title);
            for detail in &report.content.details {
                ui.label(detail);
            }
            for table in &report.content.tables {
                ui.collapsing(&table.title, |ui| {
                    super::theme::fitted_table(
                        ui,
                        &table.columns,
                        &table.rows,
                        |ui, text, heading| {
                            if heading {
                                ui.strong(text);
                            } else {
                                ui.label(text);
                            }
                        },
                    );
                });
            }
            for (figure, texture) in report.content.figures.iter().zip(&self.bulletin_textures) {
                ui.collapsing(&figure.title, |ui| {
                    let size = texture.size_vec2();
                    let width = ui.available_width().min(size.x);
                    ui.add(
                        egui::Image::new(texture)
                            .fit_to_exact_size(egui::vec2(width, size.y * width / size.x)),
                    );
                });
            }
            for note in &report.content.notes {
                ui.label(note);
            }
        }
        ui.separator();
        path_field(
            ui,
            "gis-request",
            text(
                pt,
                "Return-period map request JSON",
                "Solicitação de mapa de período de retorno JSON",
            ),
            &mut self.gis_request,
            false,
            pt,
        );
        ui.button(text(
            pt,
            "Export return-period map",
            "Exportar mapa de período de retorno",
        ))
        .clicked()
        .then(|| Task::ReturnPeriod(self.gis_request.clone()))
    }

    fn automation(&mut self, ui: &mut egui::Ui, pt: bool) -> Option<Task> {
        if self.job_path.as_os_str().is_empty() {
            self.job_path = "config/automation.toml".into();
        }
        if self.job_text.is_empty() {
            self.job_text = "".into();
        }
        path_field(
            ui,
            "job-path",
            text(pt, "Local automation TOML", "TOML local de automação"),
            &mut self.job_path,
            false,
            pt,
        );
        ui.add(
            egui::TextEdit::multiline(&mut self.job_text)
                .desired_width(f32::INFINITY)
                .desired_rows(12)
                .code_editor(),
        );
        let action = ui
            .horizontal_wrapped(|ui| {
                if ui.button(text(pt, "Load", "Carregar")).clicked() {
                    Some(AutomationTask::Load(self.job_path.clone()))
                } else if ui
                    .button(text(
                        pt,
                        "Save validated settings",
                        "Salvar configurações validadas",
                    ))
                    .clicked()
                {
                    Some(AutomationTask::Save(
                        self.job_path.clone(),
                        self.job_text.clone(),
                    ))
                } else if ui
                    .button(text(pt, "Start scheduler", "Iniciar agendador"))
                    .clicked()
                {
                    Some(AutomationTask::Serve(self.job_path.clone()))
                } else if ui
                    .button(text(pt, "Refresh status", "Atualizar estado"))
                    .clicked()
                {
                    Some(AutomationTask::Status)
                } else {
                    None
                }
            })
            .inner;
        if let Some(action) = action {
            return Some(Task::Automation(action));
        }
        ui.label(text(pt, "Job ID", "ID da tarefa"));
        ui.text_edit_singleline(&mut self.job_id);
        if ui.button(text(pt, "Run now", "Executar agora")).clicked() {
            return Some(Task::Automation(AutomationTask::RunNow(
                self.job_path.clone(),
                self.job_id.clone(),
            )));
        }
        for job in self.jobs.iter().rev().take(30) {
            ui.collapsing(
                format!("{} · {} · {:?}", job.job_id, job.slot, job.state),
                |ui| {
                    for stage in &job.stages {
                        ui.label(format!("{:?} · {:?}", stage.stage, stage.state));
                        if let Some(run_id) = &stage.run_id {
                            ui.label(run_id);
                        }
                        for finding in &stage.acquisition_findings {
                            ui.label(finding);
                        }
                        for artifact in &stage.artifacts {
                            ui.label(artifact.display().to_string());
                        }
                        if let Some(error) = &stage.error {
                            ui.label(error);
                        }
                    }
                    if let Some(error) = &job.error {
                        ui.label(error);
                    }
                },
            );
        }
        ui.separator();
        ui.strong(text(pt, "Email delivery", "Envio por e-mail"));
        ui.label(text(pt, "Subject", "Assunto"));
        ui.text_edit_singleline(&mut self.email_subject);
        ui.label(text(pt, "Message", "Mensagem"));
        ui.text_edit_multiline(&mut self.email_body);
        path_field(
            ui,
            "email-attachment",
            text(pt, "Attachment (optional)", "Anexo (opcional)"),
            &mut self.email_attachment,
            false,
            pt,
        );
        ui.add_enabled(
            !self.email_subject.trim().is_empty(),
            egui::Button::new(text(
                pt,
                "Send configured email",
                "Enviar e-mail configurado",
            )),
        )
        .clicked()
        .then(|| {
            Task::Automation(AutomationTask::Email {
                config: self.job_path.clone(),
                subject: self.email_subject.clone(),
                body: self.email_body.clone(),
                attachment: self.email_attachment.clone(),
            })
        })
    }

    fn intake(&mut self, ui: &mut egui::Ui, pt: bool, zone: &str) -> Option<Task> {
        egui::ComboBox::from_id_salt("canonical-input-kind")
            .selected_text(self.intake.label(pt))
            .show_ui(ui, |ui| {
                for kind in [
                    Intake::Observations,
                    Intake::Inventory,
                    Intake::Forecast,
                    Intake::Reservoirs,
                    Intake::Wind,
                ] {
                    ui.selectable_value(&mut self.intake, kind, kind.label(pt));
                }
            });
        path_field(
            ui,
            match self.intake {
                Intake::Observations => "intake-observations",
                Intake::Inventory => "intake-inventory",
                Intake::Forecast => "intake-forecast",
                Intake::Reservoirs => "intake-reservoirs",
                Intake::Wind => "intake-wind",
            },
            text(pt, "Canonical input", "Entrada canônica"),
            &mut self.input,
            false,
            pt,
        );
        if self.intake == Intake::Forecast {
            for (label, value) in [
                (
                    text(pt, "Provider", "Provedor"),
                    &mut self.forecast_provider,
                ),
                (text(pt, "Model", "Modelo"), &mut self.forecast_model),
                (text(pt, "Product", "Produto"), &mut self.forecast_product),
                (
                    text(pt, "Cycle (local time)", "Ciclo (hora local)"),
                    &mut self.forecast_cycle,
                ),
            ] {
                ui.label(label);
                ui.text_edit_singleline(value);
            }
        }
        if matches!(self.intake, Intake::Observations | Intake::Inventory) {
            path_field(
                ui,
                "database",
                text(pt, "Observation assets", "Dados observados"),
                &mut self.database,
                true,
                pt,
            );
            if ui
                .button(text(
                    pt,
                    "Initialize observations",
                    "Inicializar observações",
                ))
                .clicked()
            {
                return Some(Task::Init(self.database.clone(), zone.into()));
            }
        }
        if matches!(self.intake, Intake::Reservoirs | Intake::Wind) {
            ui.label(text(pt, "New canonical file", "Novo arquivo canônico"));
            let mut path = self.destination.display().to_string();
            if ui.text_edit_singleline(&mut path).changed() {
                self.destination = path.into();
            }
        }
        let submit = ui
            .add_enabled(
                !self.input.as_os_str().is_empty(),
                egui::Button::new(text(
                    pt,
                    "Import selected data",
                    "Importar dados selecionados",
                )),
            )
            .clicked();
        if !submit {
            return None;
        }
        let task = match self.intake {
            Intake::Observations => {
                Task::ObservationBatch(self.database.clone(), self.input.clone())
            }
            Intake::Inventory => Task::Inventory(self.database.clone(), self.input.clone()),
            Intake::Forecast => match self
                .forecast_cycle
                .trim()
                .parse::<NaiveDateTime>()
                .ok()
                .zip(zone.parse::<chrono_tz::Tz>().ok())
                .and_then(|(cycle, zone)| cycle.and_local_timezone(zone).single())
            {
                Some(cycle) => Task::Forecast(
                    self.input.clone(),
                    mgb_ops::store::CanonicalForecastMetadata {
                        provider: self.forecast_provider.trim().into(),
                        model: self.forecast_model.trim().into(),
                        product: self.forecast_product.trim().into(),
                        cycle_utc: cycle.to_utc(),
                    },
                ),
                None => {
                    self.notice = text(
                        pt,
                        "Enter an unambiguous local cycle time as YYYY-MM-DDTHH:MM:SS",
                        "Informe um horário local de ciclo sem ambiguidades como AAAA-MM-DDTHH:MM:SS",
                    );
                    return None;
                }
            },
            Intake::Reservoirs => Task::Forcing(
                self.input.clone(),
                self.destination.clone(),
                CanonicalForcingKind::Reservoirs,
            ),
            Intake::Wind => Task::Forcing(
                self.input.clone(),
                self.destination.clone(),
                CanonicalForcingKind::Wind,
            ),
        };
        Some(task)
    }

    fn review(
        &mut self,
        ui: &mut egui::Ui,
        pt: bool,
        project: &super::data::Project,
    ) -> Result<Option<Task>, String> {
        path_field(
            ui,
            "database",
            text(pt, "Observation assets", "Dados observados"),
            &mut self.database,
            true,
            pt,
        );
        let mut edits_task = None;
        ui.collapsing(
            text(pt, "Observation edits", "Edições de observações"),
            |ui| {
                if ui
                    .button(text(pt, "Load saved edits", "Carregar edições"))
                    .clicked()
                {
                    edits_task = Some(Ok(Task::LoadEdits));
                }
                if let Some(rows) = &mut self.review_edits {
                    let mut remove = None;
                    let mut move_up = None;
                    for (index, row) in rows.iter_mut().enumerate() {
                        ui.push_id(index, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut row.station)
                                        .hint_text("ana:123"),
                                );
                                egui::ComboBox::from_id_salt("edit-variable")
                                    .selected_text(&row.variable)
                                    .show_ui(ui, |ui| {
                                        for variable in ["rain", "flow", "level"] {
                                            ui.selectable_value(
                                                &mut row.variable,
                                                variable.into(),
                                                variable,
                                            );
                                        }
                                    });
                                ui.checkbox(&mut row.period, text(pt, "Period", "Período"));
                                if ui.small_button("↑").clicked() && index > 0 {
                                    move_up = Some(index);
                                }
                                if ui.small_button("×").clicked() {
                                    remove = Some(index);
                                }
                            });
                            ui.add(
                                egui::TextEdit::singleline(&mut row.start)
                                    .hint_text(text(pt, "Start", "Início")),
                            );
                            if row.period {
                                ui.add(egui::TextEdit::singleline(&mut row.end).hint_text(text(
                                    pt,
                                    "End (optional)",
                                    "Fim (opcional)",
                                )));
                            }
                            ui.add(egui::TextEdit::singleline(&mut row.value).hint_text(text(
                                pt,
                                "Value (blank excludes)",
                                "Valor (vazio exclui)",
                            )));
                            ui.add(
                                egui::TextEdit::singleline(&mut row.reason)
                                    .hint_text(text(pt, "Reason", "Motivo")),
                            );
                        });
                    }
                    if let Some(index) = remove {
                        rows.remove(index);
                    } else if let Some(index) = move_up {
                        rows.swap(index - 1, index);
                    }
                    if ui
                        .button(text(pt, "Add edit", "Adicionar edição"))
                        .clicked()
                    {
                        rows.push(EditRow {
                            variable: "rain".into(),
                            ..EditRow::default()
                        });
                    }
                    if ui
                        .button(text(pt, "Save edits", "Salvar edições"))
                        .clicked()
                    {
                        edits_task = Some(
                            rows.iter()
                                .map(EditRow::value)
                                .collect::<Result<_, _>>()
                                .map(Task::SaveEdits),
                        );
                    }
                }
            },
        );
        if let Some(task) = edits_task {
            return task.map(Some);
        }
        if self.end.is_empty() {
            self.end = super::runners::reference_now(&project.time_zone).unwrap_or_default();
        }
        ui.label(text(
            pt,
            "Window end (local hour)",
            "Fim do período (hora local)",
        ));
        ui.text_edit_singleline(&mut self.end);
        ui.label(text(
            pt,
            "Station ID (optional)",
            "ID da estação (opcional)",
        ));
        ui.text_edit_singleline(&mut self.station_id);
        let variable = self.variable.get_or_insert(ReviewVariable::Rain);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(variable, ReviewVariable::Rain, text(pt, "Rain", "Chuva"));
            ui.selectable_value(variable, ReviewVariable::Flow, text(pt, "Flow", "Vazão"));
            ui.selectable_value(variable, ReviewVariable::Level, text(pt, "Level", "Nível"));
        });
        ui.checkbox(&mut self.monthly, text(pt, "Calendar month", "Mês civil"));
        let available = ui
            .button(text(pt, "Availability", "Disponibilidade"))
            .clicked();
        let spatial = ui
            .add_enabled(
                *variable == ReviewVariable::Rain,
                egui::Button::new(text(
                    pt,
                    "Spatial rainfall check",
                    "Consistência espacial da chuva",
                )),
            )
            .clicked();
        if !available && !spatial {
            return Ok(None);
        }
        let station =
            (!self.station_id.trim().is_empty()).then(|| self.station_id.trim().to_string());
        let selection = match (&station, spatial) {
            (Some(station), false) => ObservationSelection {
                provider_codes: vec![],
                station_ids: vec![station.clone()],
            },
            _ => ObservationSelection {
                provider_codes: vec![],
                station_ids: project
                    .stations
                    .iter()
                    .map(|station| station.station.station_id.clone())
                    .collect(),
            },
        };
        let request = ObservationReviewRequest {
            database: self.database.clone(),
            selection,
            series_ids: Vec::new(),
            variable: *variable,
            end: self
                .end
                .parse::<NaiveDateTime>()
                .map_err(|e| e.to_string())?,
            window: if self.monthly {
                ReviewWindow::Month
            } else {
                ReviewWindow::Recent72Hours
            },
            replacement_ids: Vec::new(),
            replacements: None,
        };
        Ok(Some(if available {
            Task::Availability(request)
        } else {
            let options = mgb_ops::app::read_workspace_config(&project.config)?
                .precipitation_interpolation
                .unwrap_or_default();
            Task::Spatial(
                request,
                station,
                IdwSettings {
                    nearest_stations: options.nearest_stations,
                    power: options.power,
                },
            )
        }))
    }

    fn share(
        &mut self,
        ui: &mut egui::Ui,
        pt: bool,
        zone: &str,
        run: Option<&Path>,
    ) -> Option<Task> {
        ui.collapsing(
            text(pt, "Prune run history", "Remover histórico de execuções"),
            |ui| {
                ui.label(text(
                    pt,
                    "Remove history created before (local date and time)",
                    "Remover histórico criado antes de (data e hora locais)",
                ));
                if ui.text_edit_singleline(&mut self.prune_before).changed() {
                    self.prune_preview = None;
                }
            },
        );
        let cutoff = zone.parse::<chrono_tz::Tz>().ok().and_then(|zone| {
            use chrono::TimeZone;
            let local =
                chrono::NaiveDateTime::parse_from_str(&self.prune_before, "%Y-%m-%dT%H:%M:%S")
                    .ok()?;
            zone.from_local_datetime(&local)
                .single()
                .map(|t| t.to_utc())
        });
        if cutoff.is_some()
            && ui
                .button(text(
                    pt,
                    "Preview history cleanup",
                    "Prévia da limpeza do histórico",
                ))
                .clicked()
        {
            return Some(Task::PruneHistory(cutoff.as_ref()?.to_rfc3339(), false));
        }
        if let Some(report) = &self.prune_preview {
            ui.label(format!(
                "{} {}; {} bytes; {} {}",
                report.runs.len(),
                text(pt, "runs", "execuções"),
                report.reclaimable_bytes,
                report.protected_runs.len(),
                text(pt, "protected", "protegidas")
            ));
            ui.collapsing(text(pt, "Affected files", "Arquivos afetados"), |ui| {
                for path in &report.members {
                    ui.label(path.display().to_string());
                }
            });
            let current = cutoff
                == chrono::DateTime::parse_from_rfc3339(&report.before)
                    .ok()
                    .map(|t| t.to_utc());
            if !report.applied
                && current
                && ui
                    .button(text(
                        pt,
                        "Apply history cleanup",
                        "Aplicar limpeza do histórico",
                    ))
                    .clicked()
            {
                return Some(Task::PruneHistory(cutoff.as_ref()?.to_rfc3339(), true));
            }
        }
        ui.separator();

        path_field(
            ui,
            "bundle",
            text(pt, "Run bundle", "Pacote de execução"),
            &mut self.bundle,
            true,
            pt,
        );
        path_field(
            ui,
            "import-parent",
            text(
                pt,
                "Import location (outside managed storage)",
                "Local de importação (fora do armazenamento gerenciado)",
            ),
            &mut self.import_parent,
            true,
            pt,
        );
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(text(pt, "New folder name", "Nome da nova pasta"));
            ui.text_edit_singleline(&mut self.import_name)
                .labelled_by(label.id);
        });
        let name = Path::new(self.import_name.trim());
        let named_folder = matches!(
            (name.components().next(), name.components().nth(1)),
            (Some(std::path::Component::Normal(_)), None)
        );
        if ui
            .add_enabled(
                !self.bundle.as_os_str().is_empty()
                    && self.import_parent.is_absolute()
                    && named_folder,
                egui::Button::new(text(pt, "Import bundle", "Importar pacote")),
            )
            .clicked()
        {
            return Some(Task::Import(
                self.bundle.clone(),
                self.import_parent.join(name),
            ));
        }
        path_field(
            ui,
            "engine",
            text(
                pt,
                "Local matching engine",
                "Executável local correspondente",
            ),
            &mut self.engine,
            false,
            pt,
        );
        if ui
            .button(text(pt, "Regenerate bundle", "Regenerar pacote"))
            .clicked()
        {
            return Some(Task::Regenerate(self.bundle.clone(), self.engine.clone()));
        }
        let run = run?;
        ui.separator();
        ui.label(run.display().to_string());
        ui.label(text(pt, "New bundle directory", "Novo diretório do pacote"));
        let mut path = self.export.display().to_string();
        if ui.text_edit_singleline(&mut path).changed() {
            self.export = path.into();
        }
        path_field(
            ui,
            "preparation",
            text(
                pt,
                "Matching retained preparation (optional)",
                "Preparação retida correspondente (opcional)",
            ),
            &mut self.preparation,
            true,
            pt,
        );
        ui.button(text(
            pt,
            "Export selected run",
            "Exportar execução selecionada",
        ))
        .clicked()
        .then(|| {
            let prepared =
                (!self.preparation.as_os_str().is_empty()).then(|| self.preparation.clone());
            Task::Export(run.into(), prepared, self.export.clone())
        })
    }

    pub fn forcing(&mut self, ui: &mut egui::Ui, pt: bool, parameters: &mut RunParameters) {
        ui.heading(Form::Forcing.label(pt));
        ui.label(text(
            pt,
            "Canonical sources and explicit local or outlet sites",
            "Fontes canônicas e locais explícitos ou condições de saída",
        ));
        if self.forcing_text.is_empty() {
            let selected = parameters.forcing.clone().unwrap_or_default();
            self.forcing_text = serde_json::to_string_pretty(&selected).unwrap_or_default();
        }
        ui.add(
            egui::TextEdit::multiline(&mut self.forcing_text)
                .desired_width(f32::INFINITY)
                .desired_rows(10)
                .code_editor(),
        );
        ui.label(text(pt,
            "Sites require quantity, sampling and response settings. Stage observations require a geometry datum offset. Restart is unavailable pending qualification.",
            "Cada local exige grandeza, amostragem e resposta. Níveis observados exigem referência ao datum da geometria. Reinício indisponível até a qualificação."));
        if ui
            .button(text(
                pt,
                "Apply forcing selections",
                "Aplicar entradas do modelo",
            ))
            .clicked()
        {
            match serde_json::from_str(&self.forcing_text) {
                Ok(value) => {
                    parameters.forcing = Some(value);
                    self.selection_notice = text(
                        pt,
                        "Updated run parameters",
                        "Parâmetros da execução atualizados",
                    );
                }
                Err(error) => self.selection_notice = error.to_string(),
            }
        }
        if ui
            .button(text(pt, "Use baseline forcing", "Usar entradas da base"))
            .clicked()
        {
            parameters.forcing = None;
            self.forcing_text.clear();
        }
        ui.separator();
        ui.label(text(
            pt,
            "State capture time (after a scenario interval)",
            "Hora de gravação do estado (após um intervalo do cenário)",
        ));
        let selection = parameters.hot_start.get_or_insert_default();
        let mut date = selection.save_at.clone().unwrap_or_default();
        if ui.text_edit_singleline(&mut date).changed() {
            selection.save_at = (!date.trim().is_empty()).then_some(date);
        }
        optional_path(
            ui,
            "initial-state-bundle",
            text(
                pt,
                "Initial state bundle (optional)",
                "Pacote de estado inicial (opcional)",
            ),
            &mut selection.use_bundle,
            true,
            pt,
        );
        if selection.save_at.is_none() && selection.use_bundle.is_none() {
            parameters.hot_start = None;
        }
        let routing = &mut parameters.routing;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                routing,
                None,
                text(pt, "Engine default", "Padrão do modelo"),
            );
            ui.selectable_value(
                routing,
                Some(mgb_ops::store::RoutingMode::Inertial),
                text(pt, "Inertial", "Inercial"),
            );
            ui.add_enabled_ui(false, |ui| {
                ui.selectable_value(
                    routing,
                    Some(mgb_ops::store::RoutingMode::MuskingumCunge),
                    "Muskingum–Cunge",
                );
            });
        });
        ui.label(text(
            pt,
            "Hydraulic levels require inertial routing.",
            "Níveis hidráulicos exigem propagação inercial.",
        ));
        ui.label(&self.selection_notice);
    }

    fn show_preview(&mut self, ui: &mut egui::Ui, pt: bool) {
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        ui.separator();
        match preview {
            Output::Availability(report) => {
                for station in &report.stations {
                    ui.collapsing(
                        format!(
                            "{} · {}/{}",
                            station.station.name,
                            station.valid,
                            station.hours.len()
                        ),
                        |ui| {
                            ui.label(format!(
                                "{} {} · {} {} · {} {}",
                                text(pt, "Absent", "Ausentes"),
                                station.absent,
                                text(pt, "Null", "Nulos"),
                                station.null,
                                text(pt, "Excluded", "Excluídos"),
                                station.excluded
                            ));
                            for hour in &station.hours {
                                let value = hour
                                    .effective_value
                                    .map(|v| format!("{v:.2}"))
                                    .unwrap_or_else(|| "—".into());
                                ui.label(format!(
                                    "{} · {:?} · {}",
                                    hour.observed_at, hour.state, value
                                ));
                            }
                        },
                    );
                }
            }
            Output::Spatial(report) => {
                for station in &report.stations {
                    let value = station
                        .residual_mm
                        .map(|v| format!("{v:.2} mm"))
                        .unwrap_or_else(|| "—".into());
                    ui.label(format!("{} · {}", station.station_id, value));
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct EditRow {
    station: String,
    variable: String,
    period: bool,
    start: String,
    end: String,
    value: String,
    reason: String,
}

impl From<ObservationEdit> for EditRow {
    fn from(edit: ObservationEdit) -> Self {
        Self {
            station: edit.station_id,
            variable: edit.variable,
            period: edit.kind == ReplacementKind::Period,
            start: edit.start_at.format("%Y-%m-%dT%H:%M:%S").to_string(),
            end: edit
                .end_at
                .map(|end| end.format("%Y-%m-%dT%H:%M:%S").to_string())
                .unwrap_or_default(),
            value: edit
                .value
                .map(|value| value.to_string())
                .unwrap_or_default(),
            reason: edit.reason,
        }
    }
}

impl EditRow {
    fn value(&self) -> Result<ObservationEdit, String> {
        Ok(ObservationEdit {
            station_id: self.station.trim().to_owned(),
            variable: self.variable.clone(),
            kind: if self.period {
                ReplacementKind::Period
            } else {
                ReplacementKind::Point
            },
            start_at: super::data::timestamp(self.start.trim())?,
            end_at: (self.period && !self.end.trim().is_empty())
                .then(|| super::data::timestamp(self.end.trim()))
                .transpose()?,
            value: (!self.value.trim().is_empty())
                .then(|| self.value.trim().parse::<f64>())
                .transpose()
                .map_err(|error| error.to_string())?,
            reason: self.reason.clone(),
        })
    }
}

pub(super) fn baseline_geometry(project: &super::data::Project) -> PathBuf {
    let input = mgb_ops::app::read_workspace_config(&project.config)
        .ok()
        .and_then(|config| config.engine)
        .and_then(|engine| engine.input_dir)
        .unwrap_or_else(|| "model/input".into());
    mgb_ops::app::engine_geometry_file(&project.workspace.join(input))
}

fn destination(ui: &mut egui::Ui, label: String, path: &mut PathBuf) {
    ui.label(label);
    let mut text = path.display().to_string();
    if ui.text_edit_singleline(&mut text).changed() {
        *path = text.into();
    }
}

fn png_image(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut bytes = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("Invalid bulletin image size")?
    ];
    let info = reader.next_frame(&mut bytes).map_err(|e| e.to_string())?;
    let size = [info.width as usize, info.height as usize];
    let pixels = &bytes[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Ok(egui::ColorImage::from_rgba_unmultiplied(size, pixels)),
        png::ColorType::Rgb => Ok(egui::ColorImage::from_rgb(size, pixels)),
        _ => Err("Unexpected bulletin image color type".into()),
    }
}

fn hydrograph(ui: &mut egui::Ui, report: &HydrographReport) {
    let mut values = report
        .curves
        .iter()
        .flat_map(|curve| curve.points.iter())
        .filter_map(|point| point.value);
    let Some(first) = values.next() else {
        return;
    };
    let (min, max) = values.fold((first, first), |(min, max), value| {
        (min.min(value), max.max(value))
    });
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 160.0),
        egui::Sense::hover(),
    );
    let seconds = (report.window.end - report.window.start)
        .num_seconds()
        .max(1) as f64;
    let range = if max > min { max - min } else { 1.0 };
    let palette = [
        egui::Color32::from_rgb(54, 142, 218),
        egui::Color32::from_rgb(227, 110, 53),
        egui::Color32::from_rgb(83, 167, 119),
        egui::Color32::from_rgb(150, 117, 206),
    ];
    for (index, curve) in report.curves.iter().enumerate() {
        for pair in curve.points.windows(2) {
            let (Some(left), Some(right)) = (pair[0].value, pair[1].value) else {
                continue;
            };
            if pair[0].segment != pair[1].segment {
                continue;
            }
            let at = |time, value| {
                let offset: chrono::TimeDelta = time - report.window.start;
                let x = (offset.num_seconds() as f64 / seconds).clamp(0.0, 1.0) as f32;
                let y = ((value - min) / range) as f32;
                egui::pos2(
                    rect.left() + x * rect.width(),
                    rect.bottom() - y * rect.height(),
                )
            };
            ui.painter().line_segment(
                [at(pair[0].timestamp, left), at(pair[1].timestamp, right)],
                egui::Stroke::new(1.5, palette[index % palette.len()]),
            );
        }
    }
}

pub(super) fn grid_preview(ui: &mut egui::Ui, frame: &GridFrame, maximum: f64, title: &str) {
    ui.strong(title);
    let width = frame.grid.longitudes.len();
    let height = frame.grid.latitudes.len();
    if width == 0 || height == 0 {
        return;
    }
    let cols = width.min(64);
    let rows = height.min(64);
    let size = egui::vec2(ui.available_width(), 100.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let cell = egui::vec2(size.x / cols as f32, size.y / rows as f32);
    for y in 0..rows {
        for x in 0..cols {
            let i = ((rows - 1 - y) * height / rows) * width + x * width / cols;
            let color = if frame.valid[i] {
                let intensity = if maximum > 0.0 {
                    (255.0 * frame.values[i] / maximum).round() as u8
                } else {
                    0
                };
                egui::Color32::from_rgb(245 - intensity.min(245), 246 - intensity / 2, 250)
            } else {
                ui.visuals().faint_bg_color
            };
            let pos = rect.min + egui::vec2(x as f32 * cell.x, y as f32 * cell.y);
            ui.painter()
                .rect_filled(egui::Rect::from_min_size(pos, cell), 0.0, color);
        }
    }
}
