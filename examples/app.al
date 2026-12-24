// Reactive Web Application built with zero external dependencies (~10 KB HTML output)

app "Pulse Budget" {
  state balance: float[0..1000000] = 4200
  state spend: float[0..1000] = 180
  state savings: float[0..1000000] = 1650
  inv balance >= 0
  inv savings >= 0

  action add_income(amount: float[0..50000]) {
    balance = balance + amount
  }

  action record_expense() {
    balance = max(0, balance - spend)
  }

  action transfer_to_savings(amount: float[0..5000]) {
    let moved = min(amount, balance)
    balance = balance - moved
    savings = savings + moved
  }

  ui {
    hero(title: "Pulse Budget", subtitle: "Mathematically verified reactive personal finance app in 1 single Aleph file.")
    grid {
      stat(label: "Available Balance", value: balance, unit: "$")
      stat(label: "Savings Vault", value: savings, unit: "$")
      stat(label: "Planned Expense", value: spend, unit: "$")
    }
    card(title: "Controls") {
      progress(label: "Savings Goal ($5,000)", value: savings, max: 5000)
      slider(label: "Expense Amount", bind: spend, min: 0, max: 1000)
      row {
        btn(label: "+$250 Income", on_click: add_income(250))
        btn(label: "Record Expense", on_click: record_expense())
        btn(label: "Save $150", on_click: transfer_to_savings(150))
      }
    }
  }
}
