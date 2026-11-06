//! The monitor's tabs, their columns and how they sort.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MonitorTab {
    Cpu,
    Memory,
    Disk,
    Network,
}

impl MonitorTab {
    pub const ALL: [Self; 4] = [Self::Cpu, Self::Memory, Self::Disk, Self::Network];

    pub fn title(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Disk => "Disk",
            Self::Network => "Network",
        }
    }

    pub fn columns(self) -> &'static [ColumnId] {
        match self {
            Self::Cpu => &[
                ColumnId::ProcessName,
                ColumnId::Cpu,
                ColumnId::CpuTime,
                ColumnId::RunTime,
                ColumnId::Threads,
                ColumnId::Pid,
            ],
            Self::Memory => &[
                ColumnId::ProcessName,
                ColumnId::Memory,
                ColumnId::RealMemory,
                ColumnId::VirtualMemory,
                ColumnId::Threads,
                ColumnId::Pid,
            ],
            Self::Disk => &[
                ColumnId::ProcessName,
                ColumnId::ReadRate,
                ColumnId::WriteRate,
                ColumnId::BytesRead,
                ColumnId::BytesWritten,
                ColumnId::Pid,
            ],
            Self::Network => &[
                ColumnId::ProcessName,
                ColumnId::ReceiveRate,
                ColumnId::SendRate,
                ColumnId::BytesReceived,
                ColumnId::BytesSent,
                ColumnId::Pid,
            ],
        }
    }

    pub fn default_sort(self) -> SortState {
        let column = match self {
            Self::Cpu => ColumnId::Cpu,
            Self::Memory => ColumnId::Memory,
            Self::Disk => ColumnId::BytesWritten,
            Self::Network => ColumnId::BytesReceived,
        };
        SortState::new(column)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnId {
    ProcessName,
    Cpu,
    CpuTime,
    RunTime,
    Threads,
    Pid,
    Memory,
    RealMemory,
    VirtualMemory,
    ReadRate,
    WriteRate,
    BytesRead,
    BytesWritten,
    ReceiveRate,
    SendRate,
    BytesReceived,
    BytesSent,
}

impl ColumnId {
    pub fn title(self) -> &'static str {
        match self {
            Self::ProcessName => "Process Name",
            Self::Cpu => "% CPU",
            Self::CpuTime => "CPU Time",
            Self::RunTime => "Running For",
            Self::Threads => "Threads",
            Self::Pid => "PID",
            Self::Memory => "Memory",
            Self::RealMemory => "Real Mem",
            Self::VirtualMemory => "Virtual Mem",
            Self::ReadRate => "Read/s",
            Self::WriteRate => "Written/s",
            Self::BytesRead => "Bytes Read",
            Self::BytesWritten => "Bytes Written",
            Self::ReceiveRate => "Received/s",
            Self::SendRate => "Sent/s",
            Self::BytesReceived => "Rcvd Bytes",
            Self::BytesSent => "Sent Bytes",
        }
    }

    /// The narrowest the column gets; it widens to fit its values. `None` means the column takes
    /// the remaining width.
    pub fn width(self) -> Option<f32> {
        match self {
            Self::ProcessName => None,
            Self::Pid | Self::Threads | Self::Cpu => Some(76.),
            Self::CpuTime | Self::RunTime => Some(104.),
            Self::Memory
            | Self::RealMemory
            | Self::VirtualMemory
            | Self::ReadRate
            | Self::WriteRate
            | Self::BytesRead
            | Self::BytesWritten
            | Self::ReceiveRate
            | Self::SendRate
            | Self::BytesReceived
            | Self::BytesSent => Some(112.),
        }
    }

    /// Names and PIDs read best A to Z, measurements largest first.
    fn sorts_descending_first(self) -> bool {
        !matches!(self, Self::ProcessName | Self::Pid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortState {
    pub column: ColumnId,
    pub descending: bool,
}

impl SortState {
    pub fn new(column: ColumnId) -> Self {
        Self {
            column,
            descending: column.sorts_descending_first(),
        }
    }

    /// Clicking the active column flips it.
    pub fn clicked(self, column: ColumnId) -> Self {
        if self.column == column {
            Self {
                column,
                descending: !self.descending,
            }
        } else {
            Self::new(column)
        }
    }
}
