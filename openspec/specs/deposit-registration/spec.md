# deposit-registration Specification

## Purpose

把下一个充值地址从充值账户的扩展公钥登记进账本，使扫块只关注这些地址，且登记不接触金库私钥。

## Requirements

### Requirement: Register derives the next external address

`register` SHALL 用充值账户层扩展公钥按 `m/44'/60'/0'/0/i` 导出下一个地址。序号 SHALL 从 0 开始，之后取已登记序号的下一个。金库 Signer SHALL NOT 参与这次派生。进程 SHALL NOT 读取充值助记词或任一充值子私钥。

#### Scenario: The first address is account zero

- **WHEN** `users` 为空时执行 `register`
- **THEN** 写入的地址等于文档中 `m/44'/60'/0'/0/0` 的地址，序号为 0

#### Scenario: The next index follows the highest one

- **WHEN** 已有序号 0，再次执行 `register`
- **THEN** 新行的序号为 1，地址等于同一路径的序号 1，且与序号 0 的地址不同

#### Scenario: The vault signer is not asked to derive

- **WHEN** 执行 `register`
- **THEN** 金库 Signer 的地址仍是金库 owner，且没有用它的私钥导出充值地址

### Requirement: Registered users are unique

每个充值地址和每个派生序号 SHALL 在 `users` 中最多出现一次。用户标识 SHALL 是该序号的十进制文本。

#### Scenario: The same address cannot be inserted twice

- **WHEN** 试图写入一个已经登记的充值地址
- **THEN** 写入失败，已有行保持不变

### Requirement: Watch set is only registered addresses

扫块关注的地址集合 SHALL 等于 `users` 中的充值地址。七个固定测试账户在未被 `register` 登记时 SHALL NOT 进入这个集合。

#### Scenario: Test accounts are not watched by default

- **WHEN** 还没有执行过 `register`
- **THEN** 金库 owner、gas 站和五个外部账户都不在关注集合里
