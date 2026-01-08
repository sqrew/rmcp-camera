use anyhow::Result;
use base64::Engine;
use nokhwa::{
    pixel_format::RgbFormat,
    query,
    utils::{RequestedFormat, RequestedFormatType},
    Camera,
};
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters, ServerHandler},
    model::*,
    ErrorData as McpError,
    ServiceExt,
};
use schemars::JsonSchema;
use serde::Deserialize;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

/// Empty params for tools that don't need arguments
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EmptyParams {}

/// Parameters for capturing from camera
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CaptureParams {
    /// Camera index (0-based). Defaults to 0 (first camera).
    #[serde(default)]
    pub index: Option<u32>,

    /// Image quality: 'full', 'half', 'quarter'. Defaults to 'quarter'.
    #[serde(default)]
    pub quality: Option<String>,
}

/// Parameters for camera index
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CameraIndexParams {
    /// Camera index (0-based). Defaults to 0.
    #[serde(default)]
    pub index: Option<u32>,
}

#[derive(Debug)]
pub struct CameraServer {
    pub tool_router: ToolRouter<Self>,
}

impl Default for CameraServer {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraServer {
    pub fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
        }
    }
}

#[rmcp::tool_router]
impl CameraServer {
    #[rmcp::tool(description = "List all available cameras/webcams on the system")]
    pub async fn list_cameras(
        &self,
        Parameters(_params): Parameters<EmptyParams>,
    ) -> Result<CallToolResult, McpError> {
        let cameras = query(nokhwa::utils::ApiBackend::Auto)
            .map_err(|e| McpError::internal_error(format!("Failed to query cameras: {}", e), None))?;

        if cameras.is_empty() {
            return Ok(CallToolResult::success(vec![Content::text(
                "No cameras found.",
            )]));
        }

        let mut output = String::from("Available Cameras:\n\n");
        for (idx, cam) in cameras.iter().enumerate() {
            output.push_str(&format!(
                "Camera {}: {}\n  Index: {:?}\n  Description: {}\n\n",
                idx,
                cam.human_name(),
                cam.index(),
                cam.description(),
            ));
        }

        Ok(CallToolResult::success(vec![Content::text(output)]))
    }

    #[rmcp::tool(description = "Capture a photo from a camera. Returns base64 encoded JPEG.")]
    pub async fn capture_camera(
        &self,
        Parameters(params): Parameters<CaptureParams>,
    ) -> Result<CallToolResult, McpError> {
        let index = params.index.unwrap_or(0);
        let quality = params.quality.unwrap_or_else(|| "quarter".to_string());

        // Get camera info
        let cameras = query(nokhwa::utils::ApiBackend::Auto)
            .map_err(|e| McpError::internal_error(format!("Failed to query cameras: {}", e), None))?;

        if cameras.is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "No cameras found.",
            )]));
        }

        let cam_idx = index as usize;
        if cam_idx >= cameras.len() {
            return Ok(CallToolResult::error(vec![Content::text(format!(
                "Camera index {} not found. Available: 0-{}",
                index,
                cameras.len() - 1
            ))]));
        }

        // Open camera
        let camera_info = &cameras[cam_idx];
        let requested = RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);

        let mut camera = Camera::new(camera_info.index().clone(), requested)
            .map_err(|e| McpError::internal_error(format!("Failed to open camera: {}", e), None))?;

        // Open stream and capture frame
        camera.open_stream()
            .map_err(|e| McpError::internal_error(format!("Failed to open camera stream: {}", e), None))?;

        let frame = camera.frame()
            .map_err(|e| McpError::internal_error(format!("Failed to capture frame: {}", e), None))?;

        // Convert to image
        let decoded = frame.decode_image::<RgbFormat>()
            .map_err(|e| McpError::internal_error(format!("Failed to decode frame: {}", e), None))?;

        // Scale based on quality
        let scale = match quality.as_str() {
            "full" => 1.0,
            "half" => 0.5,
            "quarter" => 0.25,
            _ => 0.25,
        };

        let img = image::DynamicImage::ImageRgb8(decoded);
        let img = if scale < 1.0 {
            let new_width = (img.width() as f64 * scale) as u32;
            let new_height = (img.height() as f64 * scale) as u32;
            img.resize(new_width, new_height, image::imageops::FilterType::Triangle)
        } else {
            img
        };

        // Encode to JPEG
        let mut jpeg_bytes = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut jpeg_bytes);
        img.write_to(&mut cursor, image::ImageFormat::Jpeg)
            .map_err(|e| McpError::internal_error(format!("Failed to encode JPEG: {}", e), None))?;

        // Base64 encode
        let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg_bytes);

        Ok(CallToolResult::success(vec![Content::image(
            b64,
            "image/jpeg",
        )]))
    }

    #[rmcp::tool(description = "Get detailed information about a specific camera")]
    pub async fn get_camera_info(
        &self,
        Parameters(params): Parameters<CameraIndexParams>,
    ) -> Result<CallToolResult, McpError> {
        let index = params.index.unwrap_or(0);

        let cameras = query(nokhwa::utils::ApiBackend::Auto)
            .map_err(|e| McpError::internal_error(format!("Failed to query cameras: {}", e), None))?;

        if cameras.is_empty() {
            return Ok(CallToolResult::error(vec![Content::text(
                "No cameras found.",
            )]));
        }

        let cam_idx = index as usize;
        if cam_idx >= cameras.len() {
            return Ok(CallToolResult::error(vec![Content::text(format!(
                "Camera index {} not found. Available: 0-{}",
                index,
                cameras.len() - 1
            ))]));
        }

        let cam = &cameras[cam_idx];
        let output = format!(
            "Camera {}:\n  Name: {}\n  Index: {:?}\n  Description: {}\n  Misc: {}",
            index,
            cam.human_name(),
            cam.index(),
            cam.description(),
            cam.misc(),
        );

        Ok(CallToolResult::success(vec![Content::text(output)]))
    }
}

#[rmcp::tool_handler]
impl ServerHandler for CameraServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            protocol_version: ProtocolVersion::V_2024_11_05,
            capabilities: ServerCapabilities::builder().enable_tools().build(),
            server_info: Implementation::from_build_env(),
            instructions: Some("Cross-platform webcam capture MCP server. Tools: list_cameras, capture_camera, get_camera_info".into()),
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .init();

    tracing::info!("Starting rmcp-camera server");

    let server = CameraServer::new();
    let service = server.serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;

    tracing::info!("rmcp-camera server stopped");
    Ok(())
}
