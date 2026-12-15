// SPDX-License-Identifier: MIT
pragma solidity ^0.8.28;

import {Test} from "forge-std/Test.sol";
import {TestToken} from "../src/TestToken.sol";
import {Vault} from "../src/Vault.sol";

contract VaultTest is Test {
    event Transfer(address indexed from, address indexed to, uint256 value);
    event Withdrawn(address indexed to, address indexed token, uint256 amount);

    Vault internal vault;
    TestToken internal token;

    address internal owner = 0x36e6c79e20091AFB64E337F0738704f7Fe36327f;
    address internal stranger = 0xB8881Ac12d9791B9721b7BD9376E54bF67c4C3d3;
    address internal recipient = address(0xBEEF);

    function setUp() public {
        vm.prank(owner);
        vault = new Vault(owner);
        address[] memory none = new address[](0);
        uint256[] memory noAmounts = new uint256[](0);
        vm.prank(owner);
        token = new TestToken(none, noAmounts);
        vm.deal(address(vault), 10 ether);
        vm.prank(owner);
        token.mint(address(vault), 1_000 ether);
    }

    function test_ownerIsConstructorArgument() public view {
        assertEq(vault.owner(), owner);
    }

    function test_ownerWithdrawsEth() public {
        uint256 vaultBefore = address(vault).balance;
        uint256 recipientBefore = recipient.balance;

        vm.prank(owner);
        vm.expectEmit(true, true, false, true, address(vault));
        emit Withdrawn(recipient, address(0), 1 ether);
        vault.withdrawEth(recipient, 1 ether);

        assertEq(recipient.balance, recipientBefore + 1 ether);
        assertEq(address(vault).balance, vaultBefore - 1 ether);
        assertEq(vault.owner(), owner);
    }

    function test_strangerCannotWithdrawEth() public {
        uint256 vaultBefore = address(vault).balance;
        vm.prank(stranger);
        vm.expectRevert(Vault.NotOwner.selector);
        vault.withdrawEth(recipient, 1 ether);
        assertEq(address(vault).balance, vaultBefore);
    }

    function test_ownerWithdrawsToken() public {
        vm.prank(owner);
        vm.expectEmit(true, true, false, true, address(vault));
        emit Withdrawn(recipient, address(token), 25 ether);
        vault.withdrawErc20(address(token), recipient, 25 ether);

        assertEq(token.balanceOf(recipient), 25 ether);
        assertEq(token.balanceOf(address(vault)), 975 ether);
        assertEq(vault.owner(), owner);
    }

    function test_strangerCannotWithdrawToken() public {
        vm.prank(stranger);
        vm.expectRevert(Vault.NotOwner.selector);
        vault.withdrawErc20(address(token), recipient, 1 ether);
        assertEq(token.balanceOf(address(vault)), 1_000 ether);
    }

    function test_vaultReceivesEthAndToken() public {
        (bool ok,) = address(vault).call{value: 3 ether}("");
        assertTrue(ok);
        vm.prank(owner);
        token.mint(address(this), 4 ether);
        token.transfer(address(vault), 4 ether);
        assertEq(address(vault).balance, 13 ether);
        assertEq(token.balanceOf(address(vault)), 1_004 ether);
    }

    function test_insufficientEthRevertsWithoutEvent() public {
        uint256 vaultBefore = address(vault).balance;
        uint256 recipientBefore = recipient.balance;
        vm.prank(owner);
        vm.expectRevert(Vault.TransferFailed.selector);
        vault.withdrawEth(recipient, vaultBefore + 1);
        assertEq(address(vault).balance, vaultBefore);
        assertEq(recipient.balance, recipientBefore);
    }

    function test_insufficientTokenRevertsWithoutEvent() public {
        uint256 vaultBefore = token.balanceOf(address(vault));
        vm.prank(owner);
        vm.expectRevert(Vault.TransferFailed.selector);
        vault.withdrawErc20(address(token), recipient, vaultBefore + 1);
        assertEq(token.balanceOf(address(vault)), vaultBefore);
        assertEq(token.balanceOf(recipient), 0);
    }

    function test_noCallCanChangeOwner() public {
        (bool ok,) = address(vault).call(abi.encodeWithSignature("transferOwnership(address)", stranger));
        assertFalse(ok);
        assertEq(vault.owner(), owner);
    }

    function test_constructorAssignsInitialTokenBalances() public {
        address[] memory recipients = new address[](2);
        uint256[] memory amounts = new uint256[](2);
        recipients[0] = address(vault);
        amounts[0] = 1_000_000 ether;
        recipients[1] = stranger;
        amounts[1] = 10_000 ether;
        TestToken funded = new TestToken(recipients, amounts);
        assertEq(funded.balanceOf(address(vault)), 1_000_000 ether);
        assertEq(funded.balanceOf(stranger), 10_000 ether);
        assertEq(funded.balanceOf(owner), 0);
    }

    function test_tokenTransferMovesBalance() public {
        vm.prank(owner);
        token.mint(address(this), 8 ether);
        vm.expectEmit(true, true, false, true, address(token));
        emit Transfer(address(this), recipient, 3 ether);
        assertTrue(token.transfer(recipient, 3 ether));
        assertEq(token.balanceOf(address(this)), 5 ether);
        assertEq(token.balanceOf(recipient), 3 ether);
        assertEq(token.symbol(), "TEST");
    }
}
