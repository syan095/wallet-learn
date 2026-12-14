# relayer-log Specification

## Purpose

让扫块进程的运行过程落在一个日志文件里，便于对照启动、扫块、入账和失败，同时不把钥匙写出去。

## Requirements

### Requirement: The relayer appends to one log file

扫块进程 SHALL 把运行日志追加到 `data/relayer.log`。启动、正常退出、扫到的块、每笔入账和导致本轮未能导入的失败 SHALL 各有一条日志。命令结果，例如余额数字，SHALL 仍写到标准输出，不写进该文件。某一轮 RPC 或存储失败 SHALL 记下日志，并且 SHALL NOT 因此结束进程。

#### Scenario: Startup and a scanned block are logged

- **WHEN** 扫块进程启动并导入一个新块
- **THEN** `data/relayer.log` 含有启动记录，以及该块的块高和本块入账笔数

#### Scenario: Shutdown is logged

- **WHEN** 扫块进程收到中断并退出
- **THEN** 日志在进程结束前含有一条退出记录

#### Scenario: A scan failure is logged and the process continues

- **WHEN** 某一轮扫块因 RPC 或存储失败而没有导入
- **THEN** 日志含有该失败，进程仍在运行

### Requirement: Secrets stay out of the log

日志 SHALL NOT 包含充值助记词、扩展私钥、金库私钥或子私钥。

#### Scenario: A credit log has no key material

- **WHEN** 一笔入账被写入日志
- **THEN** 该记录含有交易哈希、用户和金额，且不含私钥或助记词
