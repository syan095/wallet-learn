# custody-vault Specification

## Purpose

金库保存练习用的交易所库存。只有部署时指定的 Signer 地址可以签出转出交易，合约本身不保存私钥。

## Requirements

### Requirement: Owner is the signer address

金库 SHALL 在部署时记录构造函数传入的 owner，并且该地址 SHALL 等于开发 Signer 报告的地址。

#### Scenario: Deployed owner matches signer

- **WHEN** 金库部署完成
- **THEN** 合约中的 owner 等于 Signer 的地址，也等于配置中的金库 owner 地址

### Requirement: Vault accepts inventory

金库 SHALL 能接收 ETH 和测试 ERC-20。部署 SHALL 向金库转入大于零的 ETH 和测试代币作为初始库存。

#### Scenario: Initial inventory is in the vault

- **WHEN** 部署完成
- **THEN** 金库地址上的 ETH 余额和测试代币余额都大于零

### Requirement: Only the owner can withdraw ether

金库 SHALL 提供由 owner 调用的 ETH 转出。调用者是 owner 时，指定金额转到指定地址。调用者不是 owner 时，交易回滚，余额不变。

#### Scenario: Owner withdraws ether

- **WHEN** owner 调用 ETH 转出，金额不超过金库余额
- **THEN** 收款地址收到该金额，金库 ETH 余额减少同样的数量

#### Scenario: Other account cannot withdraw ether

- **WHEN** 非 owner 地址调用同一转出函数
- **THEN** 调用回滚，金库 ETH 余额不变

### Requirement: Only the owner can withdraw the test token

金库 SHALL 提供由 owner 调用的 ERC-20 转出，规则与 ETH 转出相同。

#### Scenario: Owner withdraws tokens

- **WHEN** owner 调用代币转出，金额不超过金库的测试代币余额
- **THEN** 收款地址的测试代币增加该金额，金库的测试代币减少同样的数量

#### Scenario: Other account cannot withdraw tokens

- **WHEN** 非 owner 地址调用代币转出
- **THEN** 调用回滚，金库的测试代币余额不变

### Requirement: Owner rotation is not available

金库 SHALL NOT 提供更换 owner 的函数。源码中可以保留说明将来要加旋转钥匙的 TODO。

#### Scenario: No function changes the owner

- **WHEN** 查看金库的公开接口
- **THEN** 不存在能修改 owner 的函数，部署后的 owner 保持不变
