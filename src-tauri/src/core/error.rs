use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("未知的操作 ID: {0}")]
    UnknownAction(String),

    #[error("参数校验失败: {0}")]
    InvalidInput(String),

    #[error("需要管理员权限: {0}")]
    ElevationRequired(String),

    #[error("用户取消了 UAC 授权或提权进程启动失败: {0}")]
    ElevationCancelled(String),

    #[error("提权通道通信失败: {0}")]
    ElevationIpc(String),

    #[error("未找到对应的记录: {0}")]
    NotFound(String),

    #[error("该操作不支持回滚或已完成回滚: {0}")]
    RollbackUnavailable(String),

    #[error("数据库错误: {0}")]
    Storage(String),

    #[error("系统接口调用失败: {0}")]
    System(String),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub code: &'static str,
    pub message: String,
    pub needs_elevation: bool,
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownAction(_) => "UNKNOWN_ACTION",
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::ElevationRequired(_) => "ELEVATION_REQUIRED",
            Self::ElevationCancelled(_) => "ELEVATION_CANCELLED",
            Self::ElevationIpc(_) => "ELEVATION_IPC",
            Self::NotFound(_) => "NOT_FOUND",
            Self::RollbackUnavailable(_) => "ROLLBACK_UNAVAILABLE",
            Self::Storage(_) => "STORAGE_ERROR",
            Self::System(_) => "SYSTEM_ERROR",
        }
    }

    pub fn to_payload(&self) -> ErrorPayload {
        ErrorPayload {
            code: self.code(),
            message: self.to_string(),
            needs_elevation: matches!(
                self,
                Self::ElevationRequired(_) | Self::ElevationCancelled(_)
            ),
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_payload().serialize(serializer)
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Storage(value.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(value: serde_json::Error) -> Self {
        Self::InvalidInput(format!("JSON 解析失败: {value}"))
    }
}

pub type AppResult<T> = Result<T, AppError>;
