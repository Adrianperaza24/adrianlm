import { Layout, Model } from "flexlayout-react";
import "flexlayout-react/style/light.css";
import "./styles.css";

var json = {
  global: {},
  borders: [],
  layout: {
    type: "row",
    weight: 100,
    children: [
      {
        type: "tabset",
        weight: 50,
        children: [
          {
            type: "tab",
            name: "One",
            component: "placeholder",
          },
        ],
      },
      {
        type: "tabset",
        weight: 50,
        children: [
          {
            type: "tab",
            name: "Two",
            component: "placeholder",
          },
        ],
      },
    ],
  },
};

export default function App() {
  const model = Model.fromJson(json);
  const factory = (node) => {
    var component = node.getComponent();

    if (component === "placeholder") {
      return <div className="placeholder">{node.getName()}</div>;
    }
  };

  return <Layout model={model} factory={factory} />;
}
