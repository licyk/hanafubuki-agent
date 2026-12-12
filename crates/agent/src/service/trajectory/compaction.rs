use crate::trajectory::{CompactionInfo, CompactionStage, RowStatus, TrajectoryRow};

pub(super) fn describe(row: &mut TrajectoryRow, info: Box<CompactionInfo>) {
    let (label, status) = match info.stage {
        CompactionStage::Reserved => ("Compaction requested", RowStatus::Waiting),
        CompactionStage::Running => ("Compaction started", RowStatus::Running),
        CompactionStage::Generated => ("Summary generated", RowStatus::Completed),
        CompactionStage::Installed => ("Context installed", RowStatus::Completed),
        CompactionStage::Failed => ("Compaction failed", RowStatus::Failed),
        CompactionStage::Cancelled => ("Compaction cancelled", RowStatus::Cancelled),
        CompactionStage::Discarded => ("Summary discarded", RowStatus::Interrupted),
        CompactionStage::Folded => ("Context folded", RowStatus::Completed),
        CompactionStage::Fallback => ("Compression fallback", RowStatus::Failed),
        CompactionStage::Unknown => ("Compaction", RowStatus::Unknown),
    };
    row.label = label.into();
    row.status = Some(status);
    row.turn = info.turn;
    row.call_id = info.fold.as_ref().map(|f| f.call_id.clone());
    row.started_ms = Some(
        info.at_ms
            .saturating_sub(info.elapsed_ms.unwrap_or_default()),
    );
    row.elapsed_ms = info.elapsed_ms;
    row.compaction = Some(info);
}
