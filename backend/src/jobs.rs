//! 手动与巡检共用队列、账号互斥及挑战并发限制
use crate::{
    detector, model,
    storage::{self, Record, Sample, Usage},
};
use futures_util::{StreamExt, stream};
use gateway_plugin_sdk::{
    ErrorCode, PluginFault,
    client::{CallCancellation, HostClient},
};
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::Instant,
};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Serialize)]
pub struct Progress {
    pub model: String,
    pub done: usize,
    pub total: usize,
    pub cancelling: bool,
    pub status: String,
}

pub struct Active {
    pub progress: Progress,
    pub cancel: CancellationToken,
    pub record_id: String,
    pub inspection_round: Option<String>,
}
pub struct Job {
    pub account: String,
    pub key: String,
    pub record: Record,
    pub cancel: CancellationToken,
}

pub struct Jobs {
    pub active: Mutex<HashMap<String, Active>>,
    queue: Mutex<VecDeque<Job>>,
    slots: Semaphore,
    pub mutation: Mutex<()>,
    pub storage_error: Mutex<Option<String>>,
}

impl Default for Jobs {
    fn default() -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            queue: Mutex::new(VecDeque::new()),
            slots: Semaphore::new(6),
            mutation: Mutex::new(()),
            storage_error: Mutex::new(None),
        }
    }
}

impl Jobs {
    pub async fn submit(
        &self,
        host: &HostClient,
        account: String,
        key: String,
        model: String,
        effort: Option<model::ReasoningEffort>,
        concurrency: usize,
    ) -> Result<bool, PluginFault> {
        self.submit_inspection(host, account, key, model, effort, concurrency, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn submit_inspection(
        &self,
        host: &HostClient,
        account: String,
        key: String,
        model: String,
        effort: Option<model::ReasoningEffort>,
        concurrency: usize,
        inspection: Option<storage::InspectionOrigin>,
    ) -> Result<bool, PluginFault> {
        let _guard = self.mutation.lock().await;
        if self.active.lock().await.contains_key(&account) {
            return Ok(false);
        }
        let cancel = CancellationToken::new();
        let record = Record {
            id: inspection.as_ref().map_or_else(
                || uuid::Uuid::now_v7().to_string(),
                |o| inspection_record_id(&o.round_id, &account),
            ),
            model: model.clone(),
            reasoning_effort: effort,
            time: chrono::Utc::now().to_rfc3339(),
            status: "queued".into(),
            error: None,
            duration_ms: 0,
            concurrency,
            detector_revision: detector::revision().into(),
            rule_version: Some(storage::RULE_VERSION),
            assessment: None,
            reference_covered: Some(detector::covers(&model)),
            samples: Vec::new(),
            attribution: None,
            usage: Usage::default(),
            inspection,
        };
        storage::update(host, &account, Some(&record)).await?;
        self.active.lock().await.insert(
            account.clone(),
            Active {
                record_id: record.id.clone(),
                inspection_round: record.inspection.as_ref().map(|o| o.round_id.clone()),
                progress: Progress {
                    model,
                    done: 0,
                    total: 3,
                    cancelling: false,
                    status: "queued".into(),
                },
                cancel: cancel.clone(),
            },
        );
        self.queue.lock().await.push_back(Job {
            account,
            key,
            record,
            cancel,
        });
        Ok(true)
    }

    pub async fn cancel(&self, accounts: &[String]) -> usize {
        let mut active = self.active.lock().await;
        let mut count = 0;
        for id in accounts {
            if let Some(a) = active.get_mut(id) {
                a.cancel.cancel();
                a.progress.cancelling = true;
                count += 1;
            }
        }
        count
    }

    pub async fn cancel_round(&self, round: &str) {
        for active in self.active.lock().await.values_mut() {
            if active.inspection_round.as_deref() == Some(round) {
                active.cancel.cancel();
                active.progress.cancelling = true;
            }
        }
    }

    pub async fn run(
        self: &Arc<Self>,
        host: HostClient,
        parent: CallCancellation,
    ) -> Result<(), PluginFault> {
        // 宿主回调只能在存活的父调用中使用；每次维护最多消费一批，下一次取得新权限快照
        let batch: Vec<_> = {
            let mut queue = self.queue.lock().await;
            let count = queue.len().min(6);
            queue.drain(..count).collect()
        };
        stream::iter(batch)
            .for_each_concurrent(6, |job| self.execute(&host, &parent, job))
            .await;
        Ok(())
    }

    async fn execute(&self, host: &HostClient, parent: &CallCancellation, mut job: Job) {
        let started = Instant::now();
        if let Some(a) = self.active.lock().await.get_mut(&job.account) {
            a.progress.status = "running".into();
        }
        let samples = challenges();
        let job_ref = &job;
        let run = stream::iter(samples.into_iter().enumerate())
            .map(|(index, sample)| async move {
                let job = job_ref;
                let permit =
                    tokio::select! {_=job.cancel.cancelled()=>None,p=self.slots.acquire()=>p.ok()};
                let sample = if let Some(_permit) = permit {
                    if let Some(origin) = &job.record.inspection
                        && crate::inspection::check_scope(host, &job.key, Some(&origin.group_ids))
                            .await
                            .is_err()
                    {
                        return (
                            index,
                            Sample {
                                error: Some("巡检Key已停用或分组绑定变化".into()),
                                ..sample
                            },
                        );
                    }
                    model::collect(
                        host,
                        &job.account,
                        &job.key,
                        &job.record.model,
                        job.record.reasoning_effort,
                        sample,
                        &job.cancel,
                    )
                    .await
                } else {
                    sample
                };
                if let Some(a) = self.active.lock().await.get_mut(&job.account) {
                    a.progress.done += 1;
                }
                (index, sample)
            })
            .buffer_unordered(job.record.concurrency)
            .collect::<Vec<_>>();
        let mut samples =
            tokio::select! {s=run=>s,_=parent.cancelled()=>{job.cancel.cancel();Vec::new()}};
        samples.sort_by_key(|(index, _)| *index);
        job.record.samples = samples.into_iter().map(|(_, sample)| sample).collect();
        for sample in &job.record.samples {
            job.record.usage.add(&sample.usage);
        }
        let outputs: Vec<_> = job
            .record
            .samples
            .iter()
            .map(|s| detector::Output {
                text: if s.accepted {
                    s.text.clone()
                } else {
                    String::new()
                },
                expected_count: s.expected_count,
            })
            .collect();
        match detector::analyze(&outputs) {
            Ok(a) => {
                job.record.status = if a.used_outputs == 3 {
                    "completed"
                } else {
                    "partial"
                }
                .into();
                job.record.attribution = Some(a);
            }
            Err(message) => {
                job.record.status = "failed".into();
                job.record.error = Some(
                    job.record
                        .samples
                        .iter()
                        .filter_map(|s| s.error.as_ref())
                        .next_back()
                        .cloned()
                        .unwrap_or_else(|| message.into()),
                );
            }
        }
        if job.cancel.is_cancelled() || parent.is_cancelled() {
            job.record.status = "cancelled".into();
            job.record.error = Some("检测已停止".into());
        }
        job.record.assessment = storage::Assessment::from_record(&job.record);
        job.record.duration_ms = started.elapsed().as_millis() as u64;
        let _guard = self.mutation.lock().await;
        if storage::update(host, &job.account, Some(&job.record))
            .await
            .is_err()
        {
            *self.storage_error.lock().await =
                Some("检测记录保存失败，请保留当前页面并检查宿主存储".into());
        }
        self.active.lock().await.remove(&job.account);
    }

    pub async fn clear(
        &self,
        host: &HostClient,
        accounts: &[String],
    ) -> Result<usize, PluginFault> {
        let _guard = self.mutation.lock().await;
        if accounts
            .iter()
            .any(|id| self.active.try_lock().map_or(true, |a| a.contains_key(id)))
        {
            return Err(PluginFault::new(
                ErrorCode::Conflict,
                "请先停止所选账号的检测",
            ));
        }
        let mut cleared = 0;
        for id in accounts {
            storage::update(host, id, None).await?;
            cleared += 1;
        }
        Ok(cleared)
    }

    pub async fn history(
        &self,
        host: &HostClient,
        account: &str,
    ) -> Result<storage::History, PluginFault> {
        let (mut history, _) = storage::load(host, account).await?;
        if !self.active.lock().await.contains_key(account) {
            for r in &mut history.records {
                if r.status == "queued" || r.status == "running" {
                    r.status = "cancelled".into();
                    r.error = Some("插件已重启或调用已中断，未自动重试".into());
                }
            }
        }
        Ok(history)
    }
}

pub fn inspection_record_id(round: &str, account: &str) -> String {
    uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_OID,
        format!("{round}/{account}").as_bytes(),
    )
    .to_string()
}

pub fn challenges() -> Vec<Sample> {
    #[derive(Deserialize)]
    struct Challenge {
        system: String,
        user_prefix: String,
        prompt: String,
        expected_count: u64,
    }
    let mut suite: Vec<Challenge> =
        serde_json::from_slice(include_bytes!("../data/enrollment-suite.json"))
            .expect("固定挑战库");
    suite.shuffle(&mut rand::rng());
    suite
        .into_iter()
        .take(3)
        .map(|c| Sample {
            instructions: c.system,
            prompt: if c.user_prefix.is_empty() {
                c.prompt
            } else {
                format!("{}\n\nFinal task:\n{}", c.user_prefix, c.prompt)
            },
            expected_count: c.expected_count,
            ..Sample::default()
        })
        .collect()
}
