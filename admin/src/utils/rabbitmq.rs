use lapin::{
    Channel, Connection, ConnectionProperties,
    options::BasicPublishOptions,
    BasicProperties,
};
use tracing::info;
use std::sync::Arc;
use tokio::sync::RwLock;

pub struct RabbitMQClient {
    channel: Arc<RwLock<Option<Channel>>>,
    url: String,
}

impl Clone for RabbitMQClient {
    fn clone(&self) -> Self {
        Self {
            channel: Arc::clone(&self.channel),
            url: self.url.clone(),
        }
    }
}

impl RabbitMQClient {
    pub async fn new(url: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let client = Self {
            channel: Arc::new(RwLock::new(None)),
            url: url.to_string(),
        };
        client.connect().await?;
        Ok(client)
    }

    /// Create a client without connecting — will attempt to connect on first use
    pub fn new_disconnected(url: &str) -> Self {
        Self {
            channel: Arc::new(RwLock::new(None)),
            url: url.to_string(),
        }
    }

    async fn connect(&self) -> Result<(), Box<dyn std::error::Error>> {
        info!("Admin: Connecting to RabbitMQ: {}", self.url);
        let conn = Connection::connect(&self.url, ConnectionProperties::default()).await?;
        let channel = conn.create_channel().await?;
        *self.channel.write().await = Some(channel);
        info!("Admin: Connected to RabbitMQ");
        Ok(())
    }

    async fn ensure_connected(&self) -> Result<(), Box<dyn std::error::Error>> {
        let needs_reconnect = {
            let guard = self.channel.read().await;
            guard.is_none()
        };
        if needs_reconnect {
            self.connect().await?;
        }
        Ok(())
    }

    pub async fn publish_job(
        &self,
        payload: &[u8],
        routing_key: &str,
        priority: u8,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.ensure_connected().await?;

        let channel_guard = self.channel.read().await;
        let channel = channel_guard
            .as_ref()
            .ok_or("RabbitMQ not connected")?;

        channel
            .basic_publish(
                "video_processing",
                routing_key,
                BasicPublishOptions::default(),
                payload,
                BasicProperties::default()
                    .with_delivery_mode(2) // persistent
                    .with_priority(priority),
            )
            .await?;

        info!(
            "Admin: Job published to exchange 'video_processing' with routing_key '{}' (priority: {})",
            routing_key, priority
        );

        Ok(())
    }

    /// Publish a template preprocessing message to the template_preprocessing queue
    pub async fn publish_template_preprocess(
        &self,
        payload: &[u8],
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.ensure_connected().await?;

        let channel_guard = self.channel.read().await;
        let channel = channel_guard
            .as_ref()
            .ok_or("RabbitMQ not connected")?;

        channel
            .basic_publish(
                "video_processing",
                "template_preprocess",
                BasicPublishOptions::default(),
                payload,
                BasicProperties::default()
                    .with_delivery_mode(2), // persistent
            )
            .await?;

        info!("Admin: Template preprocess message published");

        Ok(())
    }
}
