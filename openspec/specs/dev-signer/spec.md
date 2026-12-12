# dev-signer Specification

## Purpose

在同一个进程里把开发私钥限制在签名实现中，让钱包服务只能请求地址和签名，从而在简化部署的同时保持钥匙边界。

## Requirements

### Requirement: Private key stays inside the signer

开发私钥 SHALL 只被签名实现读取。钱包进程的配置加载、数据库和命令行 SHALL NOT 读取这把私钥。

#### Scenario: Wallet modules start without the key

- **WHEN** 进程用一份不含私钥的配置启动
- **THEN** 启动成功，且除签名实现外的模块没有私钥这个输入

### Requirement: Signer address is the vault owner

签名实现 SHALL 报告与金库 owner 相同的地址。

#### Scenario: Reported address matches the vault

- **WHEN** 进程加载开发签名实现和已部署链的配置
- **THEN** 签名实现报告的地址等于配置中的金库 owner

### Requirement: Signer key is only the vault owner

签名实现的私钥 SHALL 是金库 owner 那一把固定钥匙，并且 SHALL NOT 派生充值地址。

#### Scenario: Only the vault address is exposed

- **WHEN** 使用本阶段的签名实现
- **THEN** 它报告的地址是金库 owner，并且不会返回充值地址

### Requirement: Signer produces a recoverable signature

签名实现 SHALL 能对 32 字节摘要签名，恢复出的地址 SHALL 等于它报告的地址。

#### Scenario: Signature recovers to the signer

- **WHEN** 用签名实现签署一个 32 字节摘要
- **THEN** 从摘要和签名恢复出的地址等于签名实现报告的地址
