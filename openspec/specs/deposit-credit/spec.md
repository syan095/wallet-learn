# deposit-credit Specification

## Purpose

把一笔已经抽出的转账变成一次用户入账。同一笔链上日志无论随区块投递多少次，余额只增加一次。

## Requirements

### Requirement: Credit uses the transfer amount

入账 SHALL 把转账事件中的金额加到收款地址所对应用户的 `pending_amount` 上，并 SHALL NOT 改变 `amount`。入账 SHALL NOT 接收该地址的链上余额，也 SHALL NOT 用余额差计算金额。原生 ETH 的资产名 SHALL 为 `eth`，日志序号 SHALL 为 -1。测试代币的资产名 SHALL 为该合约地址的校验和形式，与 `balance` 命令写入的键相同。金额 SHALL 以最小单位的十进制字符串累加。这些规则 SHALL 在导入区块时生效，并且 SHALL 能只靠提交区块来验证，不连接节点。

#### Scenario: Ether increases the ledger balance

- **WHEN** 导入的一块里有一笔发往已注册地址的 ETH，金额为 5，且该用户此前 `eth` 的 `pending_amount` 和 `amount` 都为 0
- **THEN** `pending_amount` 变为 5，`amount` 仍为 0，并新增一条状态为 pending、`log_index` 为 -1 的充值行

#### Scenario: A token transfer uses the event amount

- **WHEN** 导入的一块里有一笔发往已注册地址的测试代币转账，金额为 7
- **THEN** 该用户该代币的 `pending_amount` 增加 7，`amount` 不变，资产名是该代币地址的校验和形式

### Requirement: One log is credited once

同一 `deposit_id` SHALL 只入账一次。再次投递相同的链、区块哈希、交易哈希和日志序号时，`pending_amount` 和 `amount` SHALL NOT 再增加。同一交易里的不同日志序号 SHALL 各自入账。

#### Scenario: A repeated event does not add twice

- **WHEN** 同一笔已入账的转账事件随区块被再次导入
- **THEN** 充值行仍是一条，`pending_amount` 和 `amount` 保持第一次入账后的数值

#### Scenario: Two logs in one transaction both credit

- **WHEN** 同一笔交易里有两条发往已注册地址的不同日志，并随一块导入
- **THEN** 产生两个 `deposit_id`，`pending_amount` 等于两条金额之和，`amount` 不变

### Requirement: Unknown recipients are ignored

收款地址不在已注册充值地址中时，入账 SHALL NOT 写充值行，也 SHALL NOT 改变 `amount` 或 `pending_amount`。金额为 0 的转账 SHALL 同样忽略。

#### Scenario: A transfer to a test account is ignored

- **WHEN** 导入的转账收款地址是外部测试账户，且该地址未被注册
- **THEN** 充值表、`amount` 和 `pending_amount` 都不变

#### Scenario: A zero amount is ignored

- **WHEN** 转账的收款地址已注册，金额为 0，并随一块导入
- **THEN** 不写充值行，`amount` 和 `pending_amount` 不变
