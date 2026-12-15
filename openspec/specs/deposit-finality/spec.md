# deposit-finality Specification

## Purpose

入账先记在 pending。等 finalized 区块已经按哈希入库后，再沿已保存的规范链逐块把金额转入可用余额。重启不会把仍为 pending 的入账改成 finalized。

## Requirements

### Requirement: The cursor advances only through a stored finalized block

扫块取得 finalized 区块的块高和哈希后，仅当该哈希已是账本里该块高的规范块时，SHALL 沿已保存的父哈希从游标的下一块逐块走到该块，包含该块。没有游标时，SHALL 从已保存规范链的第一块开始走。该 finalized 块尚未入库时，游标和已有 pending 入账 SHALL 保持不动。块高已经低于这个 finalized 块高、但该块本身还没入库时，SHALL NOT 划转。走到的块上，只处理状态为 `pending` 的入账。没有入账的块仍 SHALL 让游标前进。已经不是 `pending` 的入账 SHALL NOT 再次划转。

#### Scenario: A deposit below the finalized height stays pending until that block is stored

- **WHEN** 账本已导入块 800 且其上有一笔新入账，节点报出的 finalized 块高是 990，块 990 尚未入库
- **THEN** 该入账仍是 pending，`pending_amount` 包含这笔金额，`amount` 不变，游标不前进

#### Scenario: The cursor walks each stored block up to the finalized block

- **WHEN** 游标在块 800，块 801 到块 1000 已按父哈希入库，节点的 finalized 块是库里的块 990，这些块上 pending 入账的收据区块哈希和块高都与库中记录相同
- **THEN** 块 801 到块 990 上的 pending 入账变为 finalized，其金额从 `pending_amount` 转入 `amount`，游标变为块 990，块 991 到块 1000 的入账仍是 pending

#### Scenario: The first saved block is included when no cursor exists

- **WHEN** 账本没有游标，已保存的规范链从块 800 连到块 1000，节点的 finalized 块是库里的块 990，pending 入账的收据区块与库中记录相同
- **THEN** 块 800 到块 990 上的 pending 入账变为 finalized，游标变为块 990，更高块上的入账仍是 pending

#### Scenario: An empty block still advances the cursor

- **WHEN** 游标的下一块已经入库，它等于节点的 finalized 块，且该块没有入账
- **THEN** 游标变为该块，`amount` 和 `pending_amount` 不变

#### Scenario: A mismatched finalized hash does not advance the cursor

- **WHEN** 账本在该块高上保存的哈希与节点给出的 finalized 哈希不同
- **THEN** 游标不前进，入账状态、`amount` 和 `pending_amount` 都不变

### Requirement: A pending deposit finalizes when its receipt block matches

划转一块时，SHALL 读取该块上每笔 `pending` 入账的收据。收据中的区块哈希和块高都与库里这笔入账的记录相同，SHALL 把状态改为 `finalized`，并从 `pending_amount` 转入 `amount`。收据缺失，或哈希、块高有任一不同，SHALL 把状态改为 `block_mismatch`，写入错误日志，不修改 `amount` 和 `pending_amount`，并且 SHALL NOT 因此结束进程。同一块上的其他匹配入账仍 SHALL 划转。游标仍 SHALL 前进。之后的划转 SHALL NOT 再处理 `block_mismatch` 的入账。

#### Scenario: A matching receipt moves the amount

- **WHEN** 一块已被定为 finalized，其上有一笔 `pending` 入账，收据的区块哈希和块高与库中记录相同
- **THEN** 该入账变为 `finalized`，`pending_amount` 减少这笔金额，`amount` 增加这笔金额

#### Scenario: A mismatched receipt is recorded and the process continues

- **WHEN** 同一块上另一笔 `pending` 入账的收据区块哈希或块高与库中记录不同
- **THEN** 该入账变为 `block_mismatch`，两个金额都不变，错误写入日志，进程仍在运行，同块上收据匹配的入账仍被划转

#### Scenario: A mismatched deposit is not finalized later

- **WHEN** 一笔入账已经是 `block_mismatch`，划转再次走到它所在的块
- **THEN** 它的状态和两个金额都不变

### Requirement: A finalized deposit is not transferred again

已经是 finalized 的入账 SHALL NOT 再次从 `pending_amount` 转入 `amount`。

#### Scenario: The same finalized block is applied twice

- **WHEN** 一块上的入账已经随着游标划转，再次把游标走到该块
- **THEN** `amount` 和 `pending_amount` 与第一次划转后相同

### Requirement: Restart leaves pending deposits pending

重新打开账本 SHALL 保持入账状态和游标。状态为 pending 的入账 SHALL 仍是 pending。下一次扫块 SHALL 从该游标继续，且仍须等到 finalized 块入库后才划转。

#### Scenario: A pending deposit survives a restart

- **WHEN** 一笔入账已是 pending，游标停在它之前的块，然后重新打开账本
- **THEN** 该入账仍是 pending，`amount` 不包含这笔金额，游标仍是那一块

### Requirement: Deposits already stored become finalized once

第一次补上入账状态时，当时已有的入账 SHALL 标为 finalized，金额留在 `amount`，这些资产的 `pending_amount` SHALL 为 0。当时已有尖端时，游标 SHALL 设为该尖端。此后打开 SHALL NOT 把 pending 入账改成 finalized。

#### Scenario: An existing deposit stays in the available balance

- **WHEN** 账本里已有一笔入账和尖端，且还没有入账状态
- **THEN** 该入账变为 finalized，`amount` 仍包含它的金额，`pending_amount` 为 0，游标等于当时的尖端

#### Scenario: A later open does not finalize a pending deposit

- **WHEN** 状态列已经存在，一笔入账是 pending，再次打开账本
- **THEN** 该入账仍是 pending
