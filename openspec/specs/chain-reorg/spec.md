# chain-reorg Specification

## Purpose

规范链与已经入账的尖端分叉时，退回到账本里仍在的共同祖先，撤销掉出去的入账，再导入新的规范链。退回过深或账本里没有这个祖先时，进程退出且余额不变。

## Requirements

### Requirement: An empty ledger takes only the current head

账本没有尖端时，扫块 SHALL 只导入当前链头这一块，且 SHALL NOT 导入块高更低的块。

#### Scenario: Earlier blocks stay out of the ledger

- **WHEN** 账本没有尖端，链上已经有多个块，扫块运行一轮
- **THEN** 尖端等于当前链头，块高低于链头的块没有写入

### Requirement: A connected gap is filled forward

尖端块高低于链头，且尖端的下一块父哈希等于尖端时，扫块 SHALL 按块高顺序导入从该下一块到链头的每个块。这次追赶 SHALL NOT 从链头沿父哈希往回取块。已在尖端上的入账 SHALL 保留。

#### Scenario: The blocks after the tip are imported in order

- **WHEN** 尖端是块 1000，链头是块 1100，块 1001 的父哈希等于块 1000
- **THEN** 尖端变为块 1100，块 1000 上的入账仍在

#### Scenario: The forward gap is longer than the rewind limit

- **WHEN** 退回深度上限是 64，尖端是块 1000，链头是块 1100，且块 1001 接在尖端上
- **THEN** 尖端变为块 1100，进程不因深度上限退出

### Requirement: The same head does not rewind

链头哈希等于当前尖端时，扫块 SHALL NOT 撤销入账，尖端和余额 SHALL 保持不变。

#### Scenario: The follower is already at the head

- **WHEN** 链头哈希等于尖端
- **THEN** 尖端和余额不变

### Requirement: A saved ancestor reported as head rewinds immediately

链头哈希是当前尖端的已保存祖先，且块高低于尖端时，扫块 SHALL 立刻把该链头当作共同祖先并退回。该链头本身 SHALL 保留。严格位于它之后的已入账区块 SHALL 被撤销：这些区块上的 pending 入账从 `pending_amount` 减去并删除，`amount` SHALL 不变，尖端 SHALL 改为该链头。这次退回 SHALL NOT 等待该链头的下一个块，也 SHALL NOT 再向节点沿父哈希取块。要撤销的块数超过上限，或退回会使 `pending_amount` 小于 0，或退回的区块上有 finalized 入账时，按对应的停机规则处理，不写入。

#### Scenario: The canonical head moves back to a saved ancestor

- **WHEN** 已入账的链是 A、B、C、D，尖端是 D，D 上的入账仍是 pending，节点报出的链头是已保存的 C，且要撤销的块数不超过上限
- **THEN** D 上的入账被删除，`pending_amount` 不再包含这笔金额，`amount` 不变，C 上的入账仍在，尖端等于 C

### Requirement: A fork rewinds to the stored ancestor and then follows the new head

链头不在已保存规范链上，且不能从当前尖端按块高接到该链头时，扫块 SHALL 沿链头的父哈希找到已保存的共同祖先。共同祖先本身 SHALL 保留。严格位于它之后的已入账区块 SHALL 被撤销：这些区块上的 pending 入账从 `pending_amount` 减去并删除，`amount` SHALL 不变，尖端改为该祖先。然后 SHALL 按块高导入祖先之后、直到链头的规范块。出现在新区块里的转账 SHALL 按新区块重新入账为 pending。要撤销的块数超过上限，或退回会使 `pending_amount` 小于 0，或退回的区块上有 finalized 入账时，按对应的停机规则处理，不写入。

#### Scenario: A credit on the dropped tip is subtracted

- **WHEN** 尖端上有一笔 pending 入账，分叉后的规范链不再包含该区块，共同祖先更早，且要撤销的块数不超过上限
- **THEN** 该入账被删除，`pending_amount` 不再包含这笔金额，`amount` 不变，尖端等于新的链头

#### Scenario: The ancestor keeps its credit

- **WHEN** 共同祖先上有一笔入账，只有它之后的区块被换掉，且被换掉的入账都是 pending
- **THEN** 祖先上的入账仍在且状态不变，`amount` 不变，祖先上若是 pending 则 `pending_amount` 仍包含这笔金额

#### Scenario: The same transaction on both branches is credited once

- **WHEN** 被撤销区块里有一笔 pending 入账，新规范区块包含同一笔交易哈希和金额，相关入账在退回前都还是 pending
- **THEN** 旧入账被删除，新区块另有一条 pending 入账，`pending_amount` 等于祖先上仍为 pending 的金额加上这一笔，`amount` 不变

#### Scenario: A different transaction replaces the dropped credit

- **WHEN** 被撤销区块里的 pending 入账没有出现在新规范区块，新区块里是另一笔转账
- **THEN** 旧入账被删除，`pending_amount` 包含新转账的金额，不包含旧转账的金额，`amount` 不变

#### Scenario: Several transactions on the new branch replace the dropped credit

- **WHEN** 被撤销区块里有一笔 pending 入账，新规范区块里有多笔不同的转账
- **THEN** 旧入账被删除，`pending_amount` 等于祖先上仍为 pending 的金额加上这几笔新转账之和，`amount` 不变

#### Scenario: Credits on every dropped block are removed

- **WHEN** 共同祖先之后有两块，每块各有一笔 pending 入账，分叉把这两块都换掉，且要撤销的块数不超过上限
- **THEN** 这两笔入账都被删除，`pending_amount` 不再包含它们，祖先上的入账仍在，尖端等于新链头，`amount` 不变

#### Scenario: A gap contains a fork

- **WHEN** 尖端低于链头不止一块，尖端的下一块父哈希不是尖端，共同祖先在已保存的链上，被撤销的入账都是 pending，且要撤销的块数不超过上限
- **THEN** 祖先之后的旧入账被删除，从祖先的下一块到链头的规范块被导入，新入账为 pending，尖端等于链头，`amount` 不变

#### Scenario: Submitting the new head again does not credit twice

- **WHEN** 一次分叉已经导入完成，再次提交同一个链头
- **THEN** `pending_amount`、`amount` 和入账条数与第一次完成时相同

#### Scenario: Ether and the test token on a dropped block are both removed

- **WHEN** 被撤销的区块同时有 ETH 和测试代币的 pending 入账
- **THEN** 这两种资产的 `pending_amount` 都减回被撤销的金额，`amount` 不变，祖先上的入账仍在

#### Scenario: Only the user credited on the dropped block loses that amount

- **WHEN** 祖先上是用户 A 的入账，被撤销区块上是用户 B 的 pending 入账
- **THEN** 用户 A 的入账仍在，用户 B 的 `pending_amount` 不再包含被撤销的金额，两边的 `amount` 不变

#### Scenario: A same-height head replaces the tip

- **WHEN** 链头块高等于尖端但哈希不同，它的父块已保存，旧尖端上的入账是 pending，且要撤销的块数不超过上限
- **THEN** 旧尖端的入账被撤销，`pending_amount` 不再包含这笔金额，`amount` 不变，尖端变为该链头

#### Scenario: A shorter canonical head drops the blocks above it

- **WHEN** 链头块高低于尖端，链头哈希不在已保存规范链上，共同祖先不高于链头，高于链头的入账是 pending，且要撤销的块数不超过上限
- **THEN** 高于链头的旧入账被撤销，`pending_amount` 不再包含这些金额，`amount` 不变，尖端等于该链头

#### Scenario: A finalized ancestor stays in the available balance

- **WHEN** 共同祖先上的入账已经是 finalized，只有它之后的 pending 入账被换掉，且 `pending_amount` 足够扣
- **THEN** 祖先上的入账仍是 finalized，`amount` 仍包含它的金额，被撤销的金额只离开 `pending_amount`

### Requirement: Rewinding past the configured depth stops without writes

要撤销的区块数大于 `max_rewind_depth` 时，扫块 SHALL NOT 修改尖端、入账或余额，进程 SHALL 退出。该深度 SHALL 来自配置文件。示例配置、`config/devnet.toml` 和部署脚本写出的值 SHALL 为 64。深度只计算从尖端退到共同祖先要拆掉的块数。

#### Scenario: The configured limit is 64

- **WHEN** 配置文件写出退回深度 64
- **THEN** 允许撤销的块数是 64

#### Scenario: One block past the limit

- **WHEN** 配置的深度是 2，分叉需要撤销 3 个已入账区块
- **THEN** 尖端、入账和余额与重组前相同，进程退出

#### Scenario: Removing exactly the configured number of blocks succeeds

- **WHEN** 配置的深度是 2，分叉需要撤销 2 个已入账区块
- **THEN** 重组完成，尖端等于新链头，进程不因深度上限退出

#### Scenario: A long new branch does not count toward the rewind limit

- **WHEN** 配置的深度是 2，分叉只撤销 1 个已入账区块，新链头比祖先高出多块
- **THEN** 重组完成，进程不因深度上限退出

### Requirement: A block that does not extend the tip is rejected on its own

直接导入一块父哈希不是当前尖端的块 SHALL 失败，尖端、入账和余额 SHALL 不变。扫块的重组 SHALL 先退回到共同祖先，再导入父哈希接得上的块。

#### Scenario: Direct import of a forked block leaves the ledger

- **WHEN** 尖端已经入账，另一块的父哈希不是该尖端，并且这次是直接导入该块
- **THEN** 导入失败，尖端、入账和余额不变

### Requirement: A rewind that would make a balance negative stops without writes

退回会使某用户某资产的 `pending_amount` 小于 0，或退回的区块上有 finalized 入账时，扫块 SHALL NOT 修改尖端、入账、`amount` 或 `pending_amount`，进程 SHALL 退出。

#### Scenario: The unwind is rolled back

- **WHEN** 被撤销区块上的 pending 入账金额大于该用户该资产当前的 `pending_amount`
- **THEN** 尖端、入账、`amount` 和 `pending_amount` 与重组前相同，进程退出

#### Scenario: A finalized deposit on a dropped block stops the rewind

- **WHEN** 被撤销区块上有一笔 finalized 入账
- **THEN** 尖端、入账、`amount` 和 `pending_amount` 与重组前相同，进程退出

### Requirement: A parent walk that leaves the saved chain stops without writes

沿父哈希走到已保存区块之外仍未命中共同祖先时，扫块 SHALL NOT 修改尖端、入账或余额，进程 SHALL 退出。

#### Scenario: The fork is older than the first saved block

- **WHEN** 账本的规范链从中途某块开始，分叉点在这块之前
- **THEN** 尖端、入账和余额不变，进程退出
