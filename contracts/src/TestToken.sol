// SPDX-License-Identifier: MIT
pragma solidity ^0.8.28;

/// @notice Minimal ERC-20 used as the exercise deposit token. Symbol is TEST.
contract TestToken {
    string public constant name = "Test";
    string public constant symbol = "TEST";
    uint8 public constant decimals = 18;

    mapping(address => uint256) public balanceOf;
    address public immutable minter;

    event Transfer(address indexed from, address indexed to, uint256 value);

    error NotMinter();
    error InsufficientBalance();
    error LengthMismatch();

    /// @param recipients Addresses that hold TEST as soon as the token exists.
    /// @param amounts Balances for `recipients`, in the token's smallest unit.
    constructor(address[] memory recipients, uint256[] memory amounts) {
        if (recipients.length != amounts.length) revert LengthMismatch();
        minter = msg.sender;
        for (uint256 i = 0; i < recipients.length; i++) {
            balanceOf[recipients[i]] += amounts[i];
            emit Transfer(address(0), recipients[i], amounts[i]);
        }
    }

    function mint(address to, uint256 amount) external {
        if (msg.sender != minter) revert NotMinter();
        balanceOf[to] += amount;
        emit Transfer(address(0), to, amount);
    }

    function transfer(address to, uint256 amount) external returns (bool) {
        if (balanceOf[msg.sender] < amount) revert InsufficientBalance();
        balanceOf[msg.sender] -= amount;
        balanceOf[to] += amount;
        emit Transfer(msg.sender, to, amount);
        return true;
    }
}
