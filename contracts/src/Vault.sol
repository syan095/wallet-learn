// SPDX-License-Identifier: MIT
pragma solidity ^0.8.28;

/// @notice Exercise custody vault. The owner is the dev signer address.
/// TODO: add transferOwnership so the owner key can be rotated. Not implemented.
contract Vault {
    address public owner;

    error NotOwner();
    error TransferFailed();
    error ZeroAddress();

    event Withdrawn(address indexed to, address indexed token, uint256 amount);

    constructor(address initialOwner) {
        if (initialOwner == address(0)) revert ZeroAddress();
        owner = initialOwner;
    }

    receive() external payable {}

    function withdrawEth(address to, uint256 amount) external {
        if (msg.sender != owner) revert NotOwner();
        (bool ok,) = to.call{value: amount}("");
        if (!ok) revert TransferFailed();
        emit Withdrawn(to, address(0), amount);
    }

    function withdrawErc20(address token, address to, uint256 amount) external {
        if (msg.sender != owner) revert NotOwner();
        (bool ok, bytes memory data) =
            token.call(abi.encodeWithSignature("transfer(address,uint256)", to, amount));
        if (!ok || (data.length != 0 && !abi.decode(data, (bool)))) revert TransferFailed();
        emit Withdrawn(to, token, amount);
    }
}
