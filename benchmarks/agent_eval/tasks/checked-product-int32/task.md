# Checked 32-Bit Product

`checked_product_int32(left: int64, right: int64) -> int64`

Multiply two signed 32-bit integers. Return the exact product if it
fits in a signed 32-bit integer and raise an error otherwise.
The function uses 64-bit parameters and a 64-bit return type for the
shared test interface. Each input is between -2,147,483,648 and
2,147,483,647 inclusive.
