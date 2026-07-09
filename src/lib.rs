use std::path::PathBuf;
use zed_extension_api::{
    self as zed,
    serde_json::{self, Map, Value},
    settings::LspSettings,
    LanguageServerInstallationStatus,
};

mod fsac;
use fsac::{acquire_fsac, FsacAcquisition};

struct FsharpExtension {}

const CUSTOM_ARGS_SETTING: &str = "fsac_custom_arguments";
const LEGACY_CUSTOM_ARGS_SETTING: &str = "fsac_custom_args";
const CUSTOM_PATH_SETTING: &str = "fsac_custom_path";
const TOOLTIP_SHOW_DOCUMENTATION_LINK_SETTING: &str = "tooltip_show_documentation_link";

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct FsAutocompleteInitOptions {
    automatic_workspace_init: bool,
    tooltip_show_documentation_link: bool,
}

fn get_string_array_setting(
    settings_object: Option<&Map<String, Value>>,
    key: &str,
) -> Vec<String> {
    settings_object
        .and_then(|s| s.get(key))
        .and_then(|v| v.as_array())
        .map(|args| {
            args.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn get_custom_args(settings_object: Option<&Map<String, Value>>) -> Vec<String> {
    let custom_args = get_string_array_setting(settings_object, CUSTOM_ARGS_SETTING);
    if !custom_args.is_empty() {
        custom_args
    } else {
        get_string_array_setting(settings_object, LEGACY_CUSTOM_ARGS_SETTING)
    }
}

fn get_bool_setting(
    settings_object: Option<&Map<String, Value>>,
    key: &str,
    default_value: bool,
) -> bool {
    settings_object
        .and_then(|s| s.get(key))
        .and_then(|v| v.as_bool())
        .unwrap_or(default_value)
}

fn get_fsac_acquisition(
    settings_object: Option<&Map<String, Value>>,
    worktree: &zed::Worktree,
    language_server_id: &zed::LanguageServerId,
    custom_args: &Vec<String>,
) -> zed::Result<FsacAcquisition> {
    if let Some(custom_path) = settings_object
        .and_then(|s| s.get(CUSTOM_PATH_SETTING))
        .and_then(|v| v.as_str())
    {
        println!(
            "Using custom fsautocomplete path from {}: {}",
            CUSTOM_PATH_SETTING, custom_path
        );
        Ok(FsacAcquisition {
            fsac_path: PathBuf::from(custom_path),
            env: worktree.shell_env(),
        })
    } else {
        match acquire_fsac(language_server_id, worktree, custom_args) {
            Ok(acquisition) => Ok(acquisition),
            Err(e) => {
                zed::set_language_server_installation_status(
                    language_server_id,
                    &LanguageServerInstallationStatus::Failed(e.clone()),
                );
                Err(e)
            }
        }
    }
}

fn get_final_args(fsac_path: PathBuf, custom_args: &[String]) -> Vec<String> {
    let mut final_args = vec![fsac_path.to_string_lossy().to_string()];
    final_args.extend_from_slice(custom_args);
    final_args.push("--adaptive-lsp-server-enabled".to_string());
    final_args
}

fn inferred_tfm_from_path(path: &std::path::Path) -> Option<String> {
    path.components()
        .filter_map(|component| component.as_os_str().to_str())
        .find(|component| component.starts_with("net") && component.len() > 3)
        .map(String::from)
}

fn env_value(env: &[(String, String)], key: &str) -> Option<String> {
    env.iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value.clone())
}

fn log_language_server_command(
    dotnet_path: &str,
    fsac_path: &std::path::Path,
    args: &[String],
    env: &[(String, String)],
) {
    println!("fsautocomplete launch dotnet path: {}", dotnet_path);
    println!(
        "fsautocomplete launch fsautocomplete.dll path: {}",
        fsac_path.to_string_lossy()
    );
    println!(
        "fsautocomplete launch selected TFM from path: {}",
        inferred_tfm_from_path(fsac_path).unwrap_or_else(|| "<unknown>".to_string())
    );
    println!("fsautocomplete launch args: {:?}", args);
    println!(
        "fsautocomplete launch env DOTNET_ROOT: {}",
        env_value(env, "DOTNET_ROOT").unwrap_or_else(|| "<unset>".to_string())
    );
    println!(
        "fsautocomplete launch env DOTNET_ROLL_FORWARD: {}",
        env_value(env, "DOTNET_ROLL_FORWARD").unwrap_or_else(|| "<unset>".to_string())
    );
    println!(
        "fsautocomplete launch env DOTNET_ROLL_FORWARD_TO_PRERELEASE: {}",
        env_value(env, "DOTNET_ROLL_FORWARD_TO_PRERELEASE")
            .unwrap_or_else(|| "<unset>".to_string())
    );
    println!(
        "fsautocomplete launch env PATH: {}",
        env_value(env, "PATH").unwrap_or_else(|| "<unset>".to_string())
    );
}

impl zed::Extension for FsharpExtension {
    fn new() -> Self
    where
        Self: Sized,
    {
        Self {}
    }

    fn language_server_command(
        &mut self,
        language_server_id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<zed::Command> {
        let dotnet_path = match worktree.which("dotnet") {
            Some(p) => p,
            None => {
                let error_msg = "dotnet executable not found in PATH".to_string();
                zed::set_language_server_installation_status(
                    language_server_id,
                    &LanguageServerInstallationStatus::Failed(error_msg.clone()),
                );
                return Err(error_msg);
            }
        };

        let settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree)?.settings;
        let settings_object = settings.as_ref().and_then(|v| v.as_object());

        let custom_args = get_custom_args(settings_object);
        let acquisition =
            get_fsac_acquisition(settings_object, worktree, language_server_id, &custom_args)?;

        let final_args = get_final_args(acquisition.fsac_path.clone(), &custom_args);
        log_language_server_command(
            &dotnet_path,
            &acquisition.fsac_path,
            &final_args,
            &acquisition.env,
        );

        Ok(zed::Command {
            command: dotnet_path,
            args: final_args,
            env: acquisition.env,
        })
    }

    fn language_server_initialization_options(
        &mut self,
        language_server_id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<Option<zed::serde_json::Value>> {
        let settings = LspSettings::for_worktree(language_server_id.as_ref(), worktree)?.settings;
        let settings_object = settings.as_ref().and_then(|v| v.as_object());
        let tooltip_show_documentation_link = get_bool_setting(
            settings_object,
            TOOLTIP_SHOW_DOCUMENTATION_LINK_SETTING,
            false,
        );

        println!(
            "fsautocomplete initialization TooltipShowDocumentationLink: {}",
            tooltip_show_documentation_link
        );

        let initialization_options = FsAutocompleteInitOptions {
            automatic_workspace_init: true,
            tooltip_show_documentation_link,
        };

        Ok(Some(serde_json::json!(initialization_options)))
    }
}

zed::register_extension!(FsharpExtension);
