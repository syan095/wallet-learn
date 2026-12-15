// SPDX-License-Identifier: MIT
pragma solidity ^0.8.28;

import {Script, console} from "forge-std/Script.sol";
import {TestToken} from "../src/TestToken.sol";
import {Vault} from "../src/Vault.sol";

/// @notice Deploys the exercise vault and TEST token onto Anvil.
/// The broadcaster is the fixed dev-signer account. Genesis already holds ETH
/// for that account, the gas station, the five external users, and the vault
/// address created by nonce 0. The token constructor assigns the initial TEST.
contract DeployScript is Script {
    address internal constant OWNER = 0x36e6c79e20091AFB64E337F0738704f7Fe36327f;
    address internal constant VAULT_ADDRESS = 0x0535b91b26437c62DD68cc35854c7608Db8BAd83;
    address internal constant TOKEN_ADDRESS = 0xa9941b637514f91162349f666b196B5048c808c0;
    address internal constant GAS_STATION = 0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3;
    address internal constant USER_1 = 0x21A673d0232eEf4Aa6A73435985df09651504229;
    address internal constant USER_2 = 0xDc3eE1fFf69720463710f0e14f4b5c0cF600D737;
    address internal constant USER_3 = 0xF24C59b31340e229f4b8F315Ee5Fa4769873Ba73;
    address internal constant USER_4 = 0xb139C826fAF2954fF74CF51BC892352666C778D8;
    address internal constant USER_5 = 0xFE6e71F2EA19DC2382e3774FfAB512a11599a1F1;

    uint256 internal constant VAULT_TOKENS = 1_000_000 ether;
    uint256 internal constant USER_TOKENS = 10_000 ether;

    function run() external {
        require(msg.sender == OWNER, "broadcaster");
        vm.startBroadcast();

        new Vault(OWNER);
        address[] memory recipients = new address[](6);
        uint256[] memory amounts = new uint256[](6);
        recipients[0] = VAULT_ADDRESS;
        amounts[0] = VAULT_TOKENS;
        recipients[1] = USER_1;
        amounts[1] = USER_TOKENS;
        recipients[2] = USER_2;
        amounts[2] = USER_TOKENS;
        recipients[3] = USER_3;
        amounts[3] = USER_TOKENS;
        recipients[4] = USER_4;
        amounts[4] = USER_TOKENS;
        recipients[5] = USER_5;
        amounts[5] = USER_TOKENS;
        new TestToken(recipients, amounts);

        vm.stopBroadcast();

        string memory toml = string.concat(
            "rpc_url = \"http://127.0.0.1:8545\"\n",
            "vault_owner = \"",
            vm.toString(OWNER),
            "\"\n",
            "vault_address = \"",
            vm.toString(VAULT_ADDRESS),
            "\"\n",
            "token_address = \"",
            vm.toString(TOKEN_ADDRESS),
            "\"\n",
            "external_accounts = [\n",
            "  \"",
            vm.toString(USER_1),
            "\",\n",
            "  \"",
            vm.toString(USER_2),
            "\",\n",
            "  \"",
            vm.toString(USER_3),
            "\",\n",
            "  \"",
            vm.toString(USER_4),
            "\",\n",
            "  \"",
            vm.toString(USER_5),
            "\",\n",
            "]\n",
            "gas_station = \"",
            vm.toString(GAS_STATION),
            "\"\n",
            "database_path = \"data/wallet.db\"\n",
            "max_rewind_depth = 64\n"
        );
        vm.writeFile("config/devnet.toml", toml);
        console.log("vault", VAULT_ADDRESS);
        console.log("token", TOKEN_ADDRESS);
    }
}
