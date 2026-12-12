# 本地测试账户

这是一套一次性生成的练习钥匙，只用于本机 Anvil。启动脚本不重新生成。不要把私钥写进 `config/devnet.toml`，那个文件只放地址。

这 7 把钥匙各自随机生成，不在充值助记词的派生路径上。充值地址只在 `register` 时从下面的助记词按 `m/44'/60'/0'/0/i` 导出，扫块只关注这些导出的地址。

`genesis.json` 给这 7 个地址准备 ETH，也给 nonce 0 部署出来的金库地址准备 50 ETH。金库 owner 用自己的 ETH 付部署 gas。测试代币的初始余额写在代币构造函数里：金库 1,000,000 TEST，五个外部账户各 10,000 TEST。gas 站没有 TEST。

公钥是未压缩格式，`04` 后面是 64 字节的 X 和 Y。地址是这 64 字节的 Keccak-256 的最后 20 字节。

## 账户 0：金库 owner，`DevSigner`

| | |
|---|---|
| 地址 | `0x36e6c79e20091AFB64E337F0738704f7Fe36327f` |
| 公钥 | `0x0415f79f91c1f3345052b2697b7d230e12e7b5cea745e20ae6cd13bfc466542a1f0d711ee9b0bf9ec371baf7b9f030c5361039cca80c775239f632848077141381` |
| 私钥 | `0xaa31172c25679c8969a8959257ab1ba3f03f847ffe664ddde5c8e07f24b9f488` |

## 账户 1：gas 站

| | |
|---|---|
| 地址 | `0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3` |
| 公钥 | `0x046a66f31537697921c8cfd4265c405572500eaaf19b8d411afd877fe869ba479c3499573b68b9aa7815e7ba80124d6be78eb186bc20162122f9601fec224c02a4` |
| 私钥 | `0x8492901e2380f1f1c8d5a044b215608fdb6874dff9f43a1b58f9c3b77940eb10` |

## 账户 2：外部用户 1

| | |
|---|---|
| 地址 | `0x21A673d0232eEf4Aa6A73435985df09651504229` |
| 公钥 | `0x0457ab96088f77e1070b0e9a80115f3106e6c5b71f8f2e632dda615b830c1ff66e5228e8c6054f41e39013d9c87c2599ed66dbae4a35604a78bdb981ee17ed844c` |
| 私钥 | `0x8c0b40c5747191c0f8247b1705621255137bbce869deaad53930d0060e18561e` |

## 账户 3：外部用户 2

| | |
|---|---|
| 地址 | `0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737` |
| 公钥 | `0x043cb9a4e8a0726e01708bd513d8f2d5720792807aaf2bb143615a1943d2bcc573044af71ea87cf81a059e8099ac3da66df960d26757e545ce2c90080b47c54d51` |
| 私钥 | `0x4fa90df830f1b2780b68ee8a378dec32082717ce885af4a40ba475a651faeb6a` |

## 账户 4：外部用户 3

| | |
|---|---|
| 地址 | `0xF24C59b31340e229f4b8F315Ee5Fa4769873Ba73` |
| 公钥 | `0x04b06a8761b0e87e3a7d76ed3ae138aa4d44d416f44fcaf0b0f1bc58e02c205bec96a42707d61b459f60e6cc63cada0ea0596cbf3432de0a52b79b5ba94d81b3ae` |
| 私钥 | `0x196202c267ed02569c1f23dcd316a8e250e33dc47c74258194e2ebc3cf3759fd` |

## 账户 5：外部用户 4

| | |
|---|---|
| 地址 | `0xb139C826fAF2954fF74CF51BC892352666C778D8` |
| 公钥 | `0x0428c555d9d38bc574236280f51ed19e9108c09a72373bbcf7d97cc593e9928ab2b02b2aeccc1b43b5984d6d5469ec727954e3decad52e6abd05923cd813cc3f59` |
| 私钥 | `0x28af2ce2d011e95480512e3cb6ae2fd50774824882728dd9c97b08cbc16fb1a4` |

## 账户 6：外部用户 5

| | |
|---|---|
| 地址 | `0xFE6e71F2EA19DC2382e3774FfAB512a11599a1F1` |
| 公钥 | `0x041a102df754ab3aa0b4a162d3dd084a505845930b008b2bf1e01d64a48b6d78a93720fddccb1908c8cfed883ce94ca56818e597fc58375ecbffada98eec0b49e3` |
| 私钥 | `0xf5c9c1968c5bf793f8bb914320bbe40e2d25746f185f8d20cc2259ee114c36e9` |

## 充值助记词

这把助记词只用于 `register`。第一个导出地址是 `m/44'/60'/0'/0/0`，与上面 7 个地址都不同。

```text
keen profit siege during add output gauge smart square taxi churn wrestle
```

| 序号 | 路径 | 地址 |
|---|---|---|
| 0 | `m/44'/60'/0'/0/0` | `0xdeea2d93EFe8C2A05f1736Dd9362246aD6724390` |
